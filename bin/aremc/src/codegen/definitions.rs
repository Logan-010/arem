//! Definition lowering: ordering and emission of compiled definitions.

use super::*;

impl<'a> Generator<'a> {
    pub(super) fn for_definition(
        checked: &'a CheckedProject,
        source: &SourceModule,
        definitions: &'a BTreeMap<Function, Definition<'a>>,
        method_functions: &'a BTreeMap<crate::infer::MethodRef, Function>,
        records: &'a BTreeMap<String, records::Record<'a>>,
        no_std: bool,
        captures: &'a Captures,
    ) -> Self {
        let module = &checked.modules[&source.path];
        Self {
            checked,
            definitions,
            expanding_partials: Vec::new(),
            partial_error: None,
            module,
            method_functions,
            used_traits: BTreeSet::new(),
            next_local: 0,
            calls: BTreeSet::new(),
            trait_calls: BTreeSet::new(),
            initialized: BTreeSet::new(),
            initializing: false,
            captures,
            instance_dispatch: None,
            expression_types: &module.expression_types,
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
            checked_patterns: &module.checked_patterns,
            variables: BTreeMap::new(),
            predicates: Vec::new(),
            callables: Vec::new(),
            async_definitions: BTreeMap::new(),
        }
    }
    pub(super) fn lower_definition(
        &mut self,
        function: Function,
        initializer: bool,
        export: Option<&str>,
    ) -> Result<(Option<String>, String), ProjectError> {
        let definition = &self.definitions[&function];
        self.initializing = initializer;
        self.predicates = definition.predicates.to_vec();
        let lowered = if initializer {
            (|| {
                let ty = self.native_type(definition.ty, definition.binding.span)?;
                let expression =
                    self.expression(&definition.binding.value, &definition.environment)?;
                Ok((Some(ty), expression))
            })()
        } else {
            self.function(
                definition.binding,
                definition.ty,
                &function,
                &definition.environment,
                definition.predicates,
                export,
            )
            .map(|code| (None, code))
        };
        if let Some(declaration) = &self.unsupported {
            return Err(self.checked.project.modules[&declaration.module]
                .error(error(declaration.span, DECLARATION_LIMIT)));
        }
        if let Some(error) = self.partial_error.take() {
            return Err(error);
        }
        lowered.map_err(|diagnostic| definition.source.error(diagnostic))
    }
}
