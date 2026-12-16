use super::*;

#[derive(Default)]
pub(super) struct SelectedImports {
    pub values: BTreeSet<String>,
    pub types: BTreeSet<String>,
    pub traits: BTreeSet<String>,
}

impl Inferencer {
    pub(super) fn select_imports(
        &self,
        path: &[String],
        selectors: Option<&[syntax::ImportSelector]>,
        values: &Environment,
        types: &BTreeMap<String, String>,
        traits: &BTreeMap<String, String>,
        span: Span,
    ) -> Result<SelectedImports, Diagnostic> {
        let Some(selectors) = selectors else {
            return Ok(SelectedImports {
                values: values.keys().cloned().collect(),
                types: types.keys().cloned().collect(),
                traits: traits.keys().cloned().collect(),
            });
        };
        let mut selected = SelectedImports::default();
        for selector in selectors {
            let name = &selector.name;
            if let Some(constructors) = &selector.constructors {
                let target = types.get(name).ok_or_else(|| {
                    self.error(
                        span,
                        format!("module `{}` exports no type `{name}`", path.join(".")),
                    )
                })?;
                for constructor in constructors {
                    if !values
                        .get(constructor)
                        .is_some_and(|scheme| scheme.constructor.as_ref() == Some(target))
                    {
                        return Err(self.error(
                            span,
                            format!("type `{name}` exports no constructor `{constructor}`"),
                        ));
                    }
                    selected.values.insert(constructor.clone());
                }
            } else if types.contains_key(name) {
                // A bare type selector never implicitly selects its constructor.
                selected.types.insert(name.clone());
            } else if traits.contains_key(name) {
                selected.traits.insert(name.clone());
            } else if values.contains_key(name) {
                selected.values.insert(name.clone());
            } else {
                return Err(self.error(
                    span,
                    format!("module `{}` exports no name `{name}`", path.join(".")),
                ));
            }
        }
        Ok(selected)
    }
}

/// Track the current import's provenance, so unopen cannot erase local names or
/// a later import from a different module. Hidden imports are not restored.
pub(super) fn update_scope<T: Clone>(
    scope: &mut BTreeMap<String, T>,
    owners: &mut BTreeMap<(u8, String), Vec<String>>,
    namespace: u8,
    path: &[String],
    name: &str,
    value: &T,
    hide: bool,
) -> bool {
    let key = (namespace, name.to_owned());
    if hide {
        if owners.get(&key).is_some_and(|owner| owner == path) {
            scope.remove(name);
            owners.remove(&key);
            return true;
        }
        false
    } else {
        scope.insert(name.to_owned(), value.clone());
        owners.insert(key, path.to_vec());
        true
    }
}
