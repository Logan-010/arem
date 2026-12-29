//! Nominal generic data layouts, boxed recursive edges, and construction.

use super::*;
use crate::infer::DefinedType;
use crate::syntax::{RecordField, TypeDeclaration};

pub(super) fn borrowed_layout(ty: &Type) -> bool {
    match ty {
        Type::Named { name, arguments } => name == "@ref" || arguments.iter().any(borrowed_layout),
        Type::Function(a, b) => borrowed_layout(a) || borrowed_layout(b),
        Type::Variable(_) => false,
    }
}

pub(super) fn elided_borrow(ty: &Type) -> bool {
    match ty {
        Type::Named { name, arguments } => {
            (name == "@ref" && arguments.len() == 1) || arguments.iter().any(elided_borrow)
        }
        Type::Function(a, b) => elided_borrow(a) || elided_borrow(b),
        Type::Variable(_) => false,
    }
}

pub(super) fn boxed_recursive_field(ty: &Type, nominal: &str) -> bool {
    ty.callable_parts().is_none()
        && io::action_result(ty).is_none()
        && crate::infer::recursive_edge(ty, nominal)
}

pub(super) struct Record<'a> {
    pub index: usize,
    pub definition: &'a DefinedType,
    pub declaration: &'a TypeDeclaration,
    source: &'a SourceModule,
}

impl Record<'_> {
    pub fn path(&self) -> String {
        if self.source.path == std::path::Path::new("Core/Result.arem") {
            return "::core::result::Result".into();
        }
        format!("super::__arem_records::__arem_record_{}", self.index)
    }

    pub fn variant_path(&self) -> String {
        if self.definition.opaque {
            format!("super::__arem_records::__arem_variants_{}", self.index)
        } else {
            self.path()
        }
    }

    // Prevent external struct literals, including for empty opaque records.
    fn marker(&self) -> String {
        let mut marker = "__arem_private".to_owned();
        while self
            .definition
            .fields
            .as_ref()
            .is_some_and(|fields| fields.iter().any(|field| field.name == marker))
            || self
                .definition
                .constructors
                .iter()
                .any(|constructor| constructor.name == marker)
        {
            marker.push('_');
        }
        marker
    }
}

pub(super) fn catalog(checked: &CheckedProject) -> BTreeMap<String, Record<'_>> {
    let mut records = BTreeMap::new();
    for (source, nominal, declaration) in checked.declared_types() {
        if declaration.rust.is_none() {
            records.insert(
                nominal.to_owned(),
                Record {
                    index: records.len(),
                    definition: &checked.entry().types[nominal],
                    declaration,
                    source,
                },
            );
        }
    }
    records
}

pub(super) fn emit(
    checked: &CheckedProject,
    records: &BTreeMap<String, Record<'_>>,
    mut pending: BTreeSet<String>,
    no_std: bool,
) -> Result<(String, bool, bool), ProjectError> {
    let mut emitted = BTreeMap::new();
    let mut allocated = false;
    let mut stored_io = false;
    while let Some(nominal) = pending.pop_first() {
        if nominal == crate::stdlib::RESULT_TYPE {
            continue;
        }
        if emitted.contains_key(&nominal) {
            continue;
        }
        let record = &records[&nominal];
        let parameters = record
            .definition
            .parameters
            .iter()
            .enumerate()
            .map(|(index, _)| {
                if index < record.definition.lifetime_count {
                    format!("'l{index}")
                } else {
                    format!("T{index}")
                }
            })
            .collect::<Vec<_>>();
        let mut generator = Generator {
            checked,
            definitions: &BTreeMap::new(),
            expanding_partials: Vec::new(),
            partial_error: None,
            module: checked.entry(),
            method_functions: &BTreeMap::new(),
            used_traits: BTreeSet::new(),
            next_local: 0,
            calls: BTreeSet::new(),
            trait_calls: BTreeSet::new(),
            initialized: BTreeSet::new(),
            initializing: false,
            captures: &BTreeMap::new(),
            instance_dispatch: None,
            expression_types: &checked.entry().expression_types,
            unsupported: None,
            no_std,
            uses_alloc: false,
            uses_callable_contracts: false,
            uses_callable_stages: false,
            uses_callable_selection: false,
            io_support: io::Support::default(),
            uses_hosted_io: false,
            records,
            used_records: BTreeSet::new(),
            checked_patterns: &checked.entry().checked_patterns,
            variables: record
                .definition
                .parameters
                .iter()
                .copied()
                .zip(parameters.iter().cloned())
                .collect(),
            predicates: Vec::new(),
            callables: Vec::new(),
            async_definitions: BTreeMap::new(),
        };
        let generated = (|| -> Result<String, Diagnostic> {
            let attributes = rust_attributes(&record.declaration.rust_attributes);
            let skip_marker = if serde_derive(&record.declaration.rust_attributes) {
                "#[serde(skip)] "
            } else {
                ""
            };
            let generics = generic_arguments(&parameters);
            let outlives = rust_outlives(&record.definition.outlives, &parameters);
            let phantom = format!(
                "::core::marker::PhantomData<({})>",
                parameters
                    .iter()
                    .map(|name| if name.starts_with('\'') {
                        format!("&{name} (),")
                    } else {
                        format!("{name},")
                    })
                    .collect::<String>()
            );
            if record.definition.fields.is_none() {
                let mut variants = Vec::new();
                for (index, constructor) in record.definition.constructors.iter().enumerate() {
                    let span = record.declaration.constructors[index].span;
                    let variant_attributes =
                        rust_attributes(&record.declaration.constructors[index].rust_attributes);
                    let name = export_name(&constructor.name, span)?;
                    variants.push(if let Some(payload) = &constructor.payload {
                        if elided_borrow(payload) {
                            return Err(error(span, "borrowed algebraic payloads require explicit lifetimes in Rust libraries"));
                        }
                        let native = generator.native_type(payload, span)?;
                        let native = if crate::infer::recursive_edge(payload, &nominal) {
                            generator.uses_alloc = true;
                            format!("::{}::boxed::Box<{native}>", generator.allocation_crate())
                        } else {
                            native
                        };
                        format!("{variant_attributes}{name}({native})")
                    } else {
                        format!("{variant_attributes}{name}")
                    });
                }
                if !parameters.is_empty() {
                    variants.push(format!(
                        "{skip_marker}{}(::core::convert::Infallible, {phantom})",
                        record.marker()
                    ));
                }
                let (attributes, inner_attributes) =
                    if record.definition.opaque && !skip_marker.is_empty() {
                        let (serde_options, remaining): (Vec<_>, Vec<_>) = record
                            .declaration
                            .rust_attributes
                            .iter()
                            .cloned()
                            .partition(|attribute| {
                                matches!(&attribute.kind,
                                    RustAttributeKind::Attribute { path, .. } if path == "serde"
                                )
                            });
                        let derives = serde_derives(&remaining).collect::<Vec<_>>().join(", ");
                        (
                            format!("{}#[serde(transparent)]\n", rust_attributes(&remaining)),
                            format!("#[derive({derives})]\n{}", rust_attributes(&serde_options)),
                        )
                    } else {
                        (attributes, String::new())
                    };
                return Ok(if record.definition.opaque {
                    format!(
                        "{attributes}pub struct __arem_record_{}{generics}{outlives} {{ pub(crate) __value: __arem_variants_{}{generics} }}\n{inner_attributes}pub(crate) enum __arem_variants_{}{generics}{outlives} {{ {} }}\n",
                        record.index,
                        record.index,
                        record.index,
                        variants.join(", ")
                    )
                } else {
                    format!(
                        "{attributes}pub enum __arem_record_{}{generics}{outlives} {{ {} }}\n",
                        record.index,
                        variants.join(", ")
                    )
                });
            }
            let mut fields = Vec::new();
            let mut parameters = Vec::new();
            let mut values = Vec::new();
            for (index, field) in record
                .definition
                .fields
                .as_ref()
                .unwrap()
                .iter()
                .enumerate()
            {
                let field_declaration = &record.declaration.fields.as_ref().unwrap()[index];
                let span = field_declaration.span;
                let field_attributes = rust_attributes(&field_declaration.rust_attributes);
                let action = io::action_result(&field.ty);
                let callable = field.ty.callable_parts().is_some();
                let parameter_type = if let Some(result) = action {
                    if record
                        .source
                        .bundled_id
                        .as_ref()
                        .is_some_and(|id| id.starts_with("Core"))
                    {
                        return Err(error(
                            span,
                            "IO record fields require allocation; define them outside Core",
                        ));
                    }
                    let result = generator.native_type(result, span)?;
                    stored_io = true;
                    generator.uses_alloc = true;
                    format!("super::__arem_io::BoxedIO<{result}>")
                } else if callable {
                    if record
                        .source
                        .bundled_id
                        .as_ref()
                        .is_some_and(|id| id.starts_with("Core"))
                    {
                        return Err(error(
                            span,
                            "callable record fields require allocation; define them outside Core",
                        ));
                    }
                    generator.callable_field_type(field, span)?
                } else {
                    if elided_borrow(&field.ty) {
                        return Err(error(
                            span,
                            "borrowed record fields require explicit lifetimes and are not supported by the Rust library backend",
                        ));
                    }
                    generator.native_type(&field.ty, span)?
                };
                let recursive = boxed_recursive_field(&field.ty, &nominal);
                let ty = if recursive {
                    generator.uses_alloc = true;
                    format!(
                        "::{}::boxed::Box<{parameter_type}>",
                        generator.allocation_crate()
                    )
                } else {
                    parameter_type.clone()
                };
                let name = export_name(&field.name, span)?;
                let visibility = if field.public { "pub" } else { "pub(crate)" };
                fields.push(format!("{field_attributes}{visibility} {name}: {ty}"));
                parameters.push(format!("__field{index}: {parameter_type}"));
                values.push(format!(
                    "{name}: {}",
                    if recursive {
                        format!(
                            "::{}::boxed::Box::new(__field{index})",
                            generator.allocation_crate()
                        )
                    } else {
                        format!("__field{index}")
                    }
                ));
            }
            let marker = record.marker();
            fields.push(format!("{skip_marker}pub(crate) {marker}: {phantom}"));
            values.push(format!("{marker}: ::core::marker::PhantomData"));
            let mut code = format!(
                "{attributes}pub struct __arem_record_{}{generics}{outlives} {{ {} }}\n",
                record.index,
                fields.join(", ")
            );
            if !record.definition.opaque {
                writeln!(
                    code,
                    "impl{generics} __arem_record_{}{generics}{outlives} {{ pub fn new({}) -> Self {{ Self {{ {} }} }} }}",
                    record.index,
                    parameters.join(", "),
                    values.join(", ")
                )
                .unwrap();
            }
            Ok(code)
        })();
        let code = generated.map_err(|diagnostic| record.source.error(diagnostic))?;
        allocated |= generator.uses_alloc;
        pending.extend(generator.used_records);
        emitted.insert(nominal, code);
    }
    if emitted.is_empty() {
        return Ok((String::new(), allocated, stored_io));
    }
    let code = emitted.into_values().collect::<String>();
    Ok((
        format!("#[allow(dead_code, non_camel_case_types)]\nmod __arem_records {{\n{code}}}\n\n"),
        allocated,
        stored_io,
    ))
}

impl Generator<'_> {
    fn callable_field_type(
        &mut self,
        field: &crate::infer::DefinedField,
        span: Span,
    ) -> Result<String, Diagnostic> {
        let Some((argument, result, once)) = callables::single_callable(&field.ty) else {
            return Err(error(
                span,
                "callable record fields require a single-stage signature without callable data or borrowed results",
            ));
        };
        let kind = if once { "FnOnce" } else { "Fn" };
        let argument = self.native_type(argument, span)?;
        let result = self.native_type(result, span)?;
        let lifetime = if let Some(lifetime) = &field.callable_lifetime {
            self.native_type(lifetime, span)?
        } else {
            "'static".into()
        };
        self.uses_alloc = true;
        Ok(format!(
            "::{}::boxed::Box<dyn ::core::ops::{kind}({argument}) -> {result} + {lifetime}>",
            self.allocation_crate()
        ))
    }

    pub(super) fn constructor(
        &mut self,
        expression: &Expr,
        nominal: &str,
        variant: usize,
        argument: Option<&Expr>,
        environment: &Environment,
    ) -> Result<String, Diagnostic> {
        let record = &self.records[nominal];
        let constructor = &record.definition.constructors[variant];
        if argument.is_some() != constructor.payload.is_some() {
            return Err(error(
                expression.span,
                "first-class constructors require full application in Rust libraries",
            ));
        }
        let native = self.native_type(
            &self.expression_types[&expression.span].clone(),
            expression.span,
        )?;
        let record = &self.records[nominal];
        let name = export_name(&constructor.name, expression.span)?;
        let path = record.variant_path();
        let opaque = record.definition.opaque;
        let recursive = constructor
            .payload
            .as_ref()
            .is_some_and(|ty| crate::infer::recursive_edge(ty, nominal));
        let value = if let Some(argument) = argument {
            let value = self.expression(argument, environment)?;
            let value = if recursive {
                self.uses_alloc = true;
                format!("::{}::boxed::Box::new({value})", self.allocation_crate())
            } else {
                value
            };
            format!("{path}::{name}({value})")
        } else {
            format!("{path}::{name}")
        };
        let value = if opaque {
            format!("{} {{ __value: {value} }}", self.records[nominal].path())
        } else {
            value
        };
        let result = self.local();
        Ok(format!("{{ let {result}: {native} = {value}; {result} }}"))
    }

    pub(super) fn record_expression(
        &mut self,
        expression: &Expr,
        base: Option<&Expr>,
        fields: &[RecordField<Expr>],
        environment: &Environment,
    ) -> Result<String, Diagnostic> {
        let ty = self.expression_types[&expression.span].clone();
        let native = self.native_type(&ty, expression.span)?;
        let Type::Named { name, .. } = &ty else {
            unreachable!("checked record")
        };
        let record = &self.records[name];
        let definition = record.definition;
        let marker = record.marker();
        let mut statements = String::new();
        let base = if let Some(base) = base {
            let value = self.expression(base, environment)?;
            let local = self.local();
            write!(statements, "let {local} = {value};").unwrap();
            Some(local)
        } else {
            None
        };
        let mut values = BTreeMap::new();
        for field in fields {
            let value = self.expression(&field.value, environment)?;
            let local = self.local();
            write!(statements, "let {local} = {value};").unwrap();
            values.insert(&field.name, local);
        }
        let mut members = Vec::new();
        for field in definition.fields.as_ref().unwrap() {
            let field_name = export_name(&field.name, expression.span)?;
            let value = values
                .get(&field.name)
                .cloned()
                .map(|value| {
                    if io::action_result(&field.ty).is_some() {
                        format!("super::__arem_io::box_action({value})")
                    } else if field.ty.callable_parts().is_some()
                        || boxed_recursive_field(&field.ty, name)
                    {
                        self.uses_alloc = true;
                        format!("::{}::boxed::Box::new({value})", self.allocation_crate())
                    } else {
                        value
                    }
                })
                .unwrap_or_else(|| {
                    format!(
                        "{}.{field_name}",
                        base.as_ref().expect("complete checked record")
                    )
                });
            members.push(format!("{field_name}: {value}"));
        }
        members.push(format!("{marker}: ::core::marker::PhantomData"));
        let path = self.records[name].path();
        let result = self.local();
        Ok(format!(
            "{{ {statements} let {result}: {native} = {path} {{ {} }}; {result} }}",
            members.join(", ")
        ))
    }
}
