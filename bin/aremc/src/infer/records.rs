//! Nominal records: construction permissions are independent of field access.

use super::*;

impl Inferencer {
    pub(super) fn record_local(&self, nominal: &str) -> bool {
        nominal
            .rsplit_once('.')
            .is_some_and(|(module, _)| module == self.module_name)
    }

    /// Select a record from context, or from unambiguous in-scope labels.
    pub(super) fn record_type(
        &mut self,
        expected: Option<&Type>,
        labels: &[&str],
        span: Span,
    ) -> Result<Type, Diagnostic> {
        if let Some(expected) = expected {
            let mut ty = self.resolve(expected);
            while let Type::Named { name, arguments } = &ty {
                if name != "@ref" {
                    break;
                }
                ty = arguments[0].clone();
            }
            if let Type::Named { name, .. } = &ty {
                if self
                    .types
                    .get(name)
                    .is_some_and(|definition| definition.fields.is_some())
                {
                    return Ok(ty);
                }
                return Err(self.error(span, format!("expected a record type, found {ty}")));
            }
            if !matches!(ty, Type::Variable(_)) {
                return Err(self.error(span, format!("expected a record type, found {ty}")));
            }
        }
        let candidates: BTreeSet<_> = self
            .type_scope
            .values()
            .filter(|name| {
                self.types
                    .get(*name)
                    .and_then(|definition| definition.fields.as_ref())
                    .is_some_and(|fields| {
                        labels
                            .iter()
                            .all(|label| fields.iter().any(|field| field.name == *label))
                    })
            })
            .cloned()
            .collect();
        if candidates.len() != 1 {
            return Err(self.error(
                span,
                if candidates.is_empty() {
                    "no in-scope record type has these fields; add a record type annotation"
                } else {
                    "ambiguous record fields; add a record type annotation"
                },
            ));
        }
        let name = candidates.into_iter().next().unwrap();
        let definition = &self.types[&name];
        let lifetime_count = definition.lifetime_count;
        let arguments = (0..definition.parameters.len())
            .map(|index| {
                let ty = self.fresh();
                if index < lifetime_count {
                    lifetime_type(ty)
                } else {
                    ty
                }
            })
            .collect();
        Ok(Type::Named { name, arguments })
    }

    pub(super) fn record_fields(&self, ty: &Type) -> Vec<(declarations::DefinedField, Type)> {
        let Type::Named { name, arguments } = ty else {
            unreachable!("checked record")
        };
        let definition = &self.types[name];
        let replacements = definition
            .parameters
            .iter()
            .copied()
            .zip(arguments.iter().map(|ty| lifetime_parameter(ty).clone()))
            .collect();
        definition
            .fields
            .as_ref()
            .unwrap()
            .iter()
            .map(|field| (field.clone(), field.ty.replace(&replacements)))
            .collect()
    }

    pub(super) fn record_access(
        &self,
        nominal: &str,
        field: &declarations::DefinedField,
        span: Span,
    ) -> Result<(), Diagnostic> {
        if !field.public && !self.record_local(nominal) {
            return Err(self.error(span, format!("record field `{}` is private", field.name)));
        }
        Ok(())
    }

    pub(super) fn record_field(
        &mut self,
        subject: &Type,
        label: &str,
        span: Span,
    ) -> Result<Type, Diagnostic> {
        let resolved = self.resolve(subject);
        let borrowed = matches!(&resolved, Type::Named { name, .. } if name == "@ref");
        let mut inner = resolved;
        while let Type::Named { name, arguments } = &inner {
            if name != "@ref" {
                break;
            }
            inner = arguments[0].clone();
        }
        let ty = self.record_type(Some(&inner), &[label], span)?;
        self.unify(&inner, &ty, span)?;
        let Type::Named { name, .. } = &ty else {
            unreachable!()
        };
        let (field, ty) = self
            .record_fields(&ty)
            .into_iter()
            .find(|(field, _)| field.name == label)
            .ok_or_else(|| self.error(span, format!("unknown record field `{label}`")))?;
        self.record_access(name, &field, span)?;
        Ok(if borrowed {
            Type::Named {
                name: "@ref".into(),
                arguments: vec![ty],
            }
        } else {
            ty
        })
    }

    pub(super) fn record_expression(
        &mut self,
        environment: &Environment,
        base: Option<&Expr>,
        fields: &[syntax::RecordField<Expr>],
        annotations: &mut AnnotationVariables,
        expected: Option<&Type>,
        span: Span,
    ) -> Result<Type, Diagnostic> {
        let base_type = base
            .map(|base| self.expression(environment, base, annotations))
            .transpose()?
            .map(|ty| self.resolve(&ty));
        if matches!(&base_type, Some(Type::Named { name, .. }) if name == "@ref") {
            return Err(self.error(
                span,
                "record updates consume an owned record, not a shared reference",
            ));
        }
        let labels: Vec<_> = fields.iter().map(|field| field.name.as_str()).collect();
        let context = match &base_type {
            Some(Type::Variable(_)) => expected.or(base_type.as_ref()),
            _ => base_type.as_ref().or(expected),
        };
        let ty = self.record_type(context, &labels, span)?;
        if let Some(base_type) = &base_type {
            self.unify(base_type, &ty, base.unwrap().span)?;
        }
        if let Some(expected) = expected {
            self.unify(&ty, expected, span)?;
        }
        let Type::Named { name, .. } = &ty else {
            unreachable!()
        };
        if !self.type_scope.values().any(|target| target == name) {
            return Err(self.error(span, "record construction requires its type to be in scope"));
        }
        if self.types[name].opaque && !self.record_local(name) {
            return Err(self.error(
                span,
                "opaque records cannot be constructed or updated outside their defining module",
            ));
        }
        let definitions = self.record_fields(&ty);
        let mut seen = BTreeSet::new();
        for field in fields {
            if !seen.insert(&field.name) {
                return Err(self.error(field.span, "duplicate record field"));
            }
            let (_, expected) = definitions
                .iter()
                .find(|(defined, _)| defined.name == field.name)
                .ok_or_else(|| {
                    self.error(field.span, format!("unknown record field `{}`", field.name))
                })?;
            self.expression_expected(environment, &field.value, annotations, expected)?;
        }
        if base.is_none() {
            for (field, _) in &definitions {
                if !seen.contains(&field.name) {
                    return Err(self.error(span, format!("missing record field `{}`", field.name)));
                }
            }
        }
        Ok(self.resolve(&ty))
    }
}
