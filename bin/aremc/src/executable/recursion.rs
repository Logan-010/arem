//! Typed factory functions tie recursive references without Rc cycles, mutable
//! cells, erased values, or executing a source function during specialization.

use super::*;

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct SpecializationKey {
    pub(super) module: PathBuf,
    pub(super) span: Span,
    pub(super) ty: Type,
    pub(super) substitutions: Substitutions,
    pub(super) captures: BTreeMap<String, Type>,
}

pub(super) struct RecursiveFunction {
    name: String,
    pub ty: Type,
    pub captures: BTreeMap<String, Type>,
    once: bool,
}

impl RecursiveFunction {
    pub fn construct(&self, generator: &Generator<'_>) -> String {
        let captures = self
            .captures
            .keys()
            .map(|name| {
                if self.once || Generator::native_copy(&self.captures[name]) {
                    generator.value_place(name)
                } else {
                    format!("&({})", generator.value_place(name))
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        format!("{}({captures})", self.name)
    }
}

impl Generator<'_> {
    pub(super) fn recursive_function(
        &mut self,
        definition: &Definition,
        substitutions: &Substitutions,
        ty: &Type,
    ) -> Result<String, ProjectError> {
        let module = &definition.module;
        let span = definition.binding.span;
        let mut captures = BTreeMap::new();
        collect_captures(
            self,
            &capture_environment(definition),
            &mut captures,
            &mut BTreeSet::new(),
        );
        let key = SpecializationKey {
            module: module.clone(),
            span,
            ty: ty.clone(),
            substitutions: substitutions.clone(),
            captures: captures.clone(),
        };
        if let Some(function) = self.recursive_functions.get(&key) {
            return Ok(function.construct(self));
        }

        let name = format!("__arem_recursive_{}", self.next);
        self.next += 1;
        let once = ty.callable_parts().is_some_and(|(_, _, once)| once);
        let saved_lifetime = std::mem::replace(&mut self.lifetime, "'env".into());
        let saved_names = std::mem::take(&mut self.named_lifetimes);
        let saved_aliases = self.value_aliases.clone();
        let native = self.native(module, span, ty)?;
        let parameters = captures
            .iter()
            .map(|(name, ty)| {
                self.native(module, span, ty).map(|native| {
                    if once || Generator::native_copy(ty) {
                        format!("{name}: {native}")
                    } else {
                        format!("{name}: &'env {native}")
                    }
                })
            })
            .collect::<Result<Vec<_>, _>>()?
            .join(", ");
        let function = Rc::new(RecursiveFunction {
            name: name.clone(),
            ty: ty.clone(),
            captures,
            once,
        });
        for name in function.captures.keys() {
            self.value_aliases.insert(
                name.clone(),
                if once || Generator::native_copy(&function.captures[name]) {
                    name.clone()
                } else {
                    format!("(*{name})")
                },
            );
        }
        self.recursive_functions.insert(key, function.clone());
        let slot = self.recursive_definitions.len();
        self.recursive_definitions.push(String::new());

        // The recursive name resolves to this concrete factory, not to another
        // template expansion. Parameters can still shadow that name normally.
        let mut environment = definition.environment.clone();
        environment.insert(
            definition.binding.name.clone(),
            Symbol::Recursive(function.clone()),
        );
        let body = if definition.binding.parameters.is_empty() {
            self.expression(
                module,
                &definition.binding.value,
                &environment,
                substitutions,
            )?
        } else {
            self.closure(
                module,
                &definition.binding.parameters,
                &definition.binding.value,
                &environment,
                substitutions,
                ty,
            )?
        };
        self.recursive_definitions[slot] = format!(
            "#[allow(unused_variables, unused_braces, unused_parens)]\nfn {name}<'env>({parameters}) -> {native} {{ {body} }}\n"
        );
        self.lifetime = saved_lifetime;
        self.named_lifetimes = saved_names;
        self.value_aliases = saved_aliases;
        Ok(function.construct(self))
    }
}
