//! Typed factory functions tie recursive references without Rc cycles, mutable
//! cells, erased values, or executing a source function during specialization.

use super::*;

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct SpecializationKey {
    module: PathBuf,
    span: Span,
    ty: Type,
    substitutions: Substitutions,
    captures: BTreeMap<String, Type>,
}

pub(super) struct RecursiveFunction {
    name: String,
    pub ty: Type,
    pub captures: BTreeMap<String, Type>,
}

impl RecursiveFunction {
    pub fn construct(&self) -> String {
        let captures = self
            .captures
            .keys()
            .map(|name| format!("{name}.clone()"))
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
        let native = self.native(module, span, ty)?;
        let mut captures = BTreeMap::new();
        collect_captures(self, &definition.environment, &mut captures, &mut BTreeSet::new());
        let key = SpecializationKey {
            module: module.clone(),
            span,
            ty: ty.clone(),
            substitutions: substitutions.clone(),
            captures: captures.clone(),
        };
        if let Some(function) = self.recursive_functions.get(&key) {
            return Ok(function.construct());
        }

        let name = format!("__arem_recursive_{}", self.next);
        self.next += 1;
        let parameters = captures
            .iter()
            .map(|(name, ty)| {
                self.native(module, span, ty)
                    .map(|native| format!("{name}: ::std::rc::Rc<{native}>"))
            })
            .collect::<Result<Vec<_>, _>>()?
            .join(", ");
        let function = Rc::new(RecursiveFunction {
            name: name.clone(),
            ty: ty.clone(),
            captures,
        });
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
            "#[allow(unused_variables, unused_braces, unused_parens)]\nfn {name}({parameters}) -> {native} {{ {body} }}\n"
        );
        Ok(function.construct())
    }
}
