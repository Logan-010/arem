//! Editor queries use the same scopes as ordinary inference and stop at the probe.

use super::*;

pub const COMPLETION_PROBE: &str = "AremCompletionProbe";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CompletionKind {
    Value,
    Function,
    Constructor,
    Type,
    Trait,
    Module,
    Method,
    Field,
}

pub struct Completion {
    pub name: String,
    pub kind: CompletionKind,
    pub detail: Option<String>,
    pub definition: Option<SourceLocation>,
    /// The exported type selector for a constructor, if the module also exports its type.
    pub constructor_of: Option<String>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum CompletionSite {
    #[default]
    Unknown,
    Value,
    Type,
    Trait,
    Field,
}

#[derive(Default)]
pub struct CompletionScope {
    pub items: Vec<Completion>,
    pub site: CompletionSite,
    /// The current top-level item, and the end of the preceding item.
    pub declaration: Option<(usize, usize)>,
    pub opened: BTreeSet<Vec<String>>,
    /// Source snapshots for the definitions returned in `items`.
    pub modules: BTreeMap<PathBuf, crate::project::SourceModule>,
}

pub(super) struct CompletionQuery {
    entry: PathBuf,
    probe: Span,
    scope: CompletionScope,
}

pub(crate) fn complete_project(project: &Project, probe: Span) -> CompletionScope {
    let mut scope = CompletionScope::default();
    let mut previous_end = 0;
    for item in &project.modules[&project.entry].syntax.items {
        if item.span().end >= probe.end {
            scope.declaration = Some((item.span().start, previous_end));
            break;
        }
        if let Item::Open {
            rust: false, path, ..
        } = item
        {
            scope.opened.insert(path.clone());
        }
        previous_end = item.span().end;
    }
    let mut inferencer = Inferencer {
        completion: Some(CompletionQuery {
            entry: project.entry.clone(),
            probe,
            scope,
        }),
        ..Inferencer::default()
    };
    let _ = inferencer.project(project, false);
    inferencer.completion.unwrap().scope
}

pub(crate) fn complete_exports(
    project: &Project,
    prefix: &str,
) -> Result<Vec<Completion>, ProjectError> {
    let mut inferencer = Inferencer::default();
    let (checked, exports) = inferencer.project_with_exports(project, false)?;
    let entry = &checked[&project.entry];
    let mut items: Vec<_> = exports[&project.entry]
        .iter()
        .filter(|(name, _)| name.starts_with(prefix))
        .map(|(name, scheme)| {
            let ty = inferencer.resolve(&scheme.ty);
            Completion {
                name: name.clone(),
                kind: value_kind(scheme, &ty),
                detail: Some(ty.to_string()),
                definition: scheme.definition.clone(),
                constructor_of: scheme.constructor.as_ref().and_then(|owner| {
                    entry
                        .type_exports
                        .iter()
                        .find_map(|(name, canonical)| (canonical == owner).then(|| name.clone()))
                }),
            }
        })
        .collect();
    for (exports, kind) in [
        (&entry.type_exports, CompletionKind::Type),
        (&entry.trait_exports, CompletionKind::Trait),
    ] {
        items.extend(
            exports
                .iter()
                .filter(|(name, _)| name.starts_with(prefix))
                .map(|(name, canonical)| Completion {
                    name: name.clone(),
                    kind,
                    detail: Some(inferencer.nominal_detail(canonical, name, kind)),
                    definition: match kind {
                        CompletionKind::Type => inferencer.type_definitions.get(canonical),
                        _ => inferencer.trait_definitions.get(canonical),
                    }
                    .cloned(),
                    constructor_of: None,
                }),
        );
    }
    Ok(items)
}

fn value_kind(scheme: &Scheme, ty: &Type) -> CompletionKind {
    if scheme.constructor.is_some() {
        CompletionKind::Constructor
    } else if matches!(ty, Type::Function(..))
        || matches!(ty, Type::Named { name, .. } if name == "FnOnce")
    {
        CompletionKind::Function
    } else {
        CompletionKind::Value
    }
}

type Candidates = BTreeMap<String, Completion>;

fn add(
    items: &mut Candidates,
    name: &str,
    prefix: &str,
    kind: CompletionKind,
    definition: Option<&SourceLocation>,
    detail: impl FnOnce() -> Option<String>,
) {
    let Some(member) = name.strip_prefix(prefix) else {
        return;
    };
    if let Some((namespace, _)) = member.split_once('.') {
        items.entry(namespace.into()).or_insert_with(|| Completion {
            name: namespace.into(),
            kind: CompletionKind::Module,
            detail: None,
            definition: None,
            constructor_of: None,
        });
    } else {
        items.insert(
            member.into(),
            Completion {
                name: member.into(),
                kind,
                detail: detail(),
                definition: definition.cloned(),
                constructor_of: None,
            },
        );
    }
}

fn qualifier(path: &[String]) -> String {
    let parents = &path[..path.len() - 1];
    if parents.is_empty() {
        String::new()
    } else {
        format!("{}.", parents.join("."))
    }
}

impl Inferencer {
    fn nominal_detail(&self, canonical: &str, spelling: &str, kind: CompletionKind) -> String {
        let (keyword, parameters) = match kind {
            CompletionKind::Type => {
                let ty = &self.types[canonical];
                (
                    if ty.opaque { "opaque type" } else { "type" },
                    &ty.parameters,
                )
            }
            _ => ("trait", &self.traits[canonical].parameters),
        };
        let application = Type::Named {
            name: spelling.into(),
            arguments: parameters.iter().copied().map(Type::Variable).collect(),
        };
        format!("{keyword} {application}")
    }

    pub(super) fn at_completion(&self, span: Span, name: &str) -> bool {
        name == COMPLETION_PROBE
            && self.completion.as_ref().is_some_and(|query| {
                query.entry == self.module_path
                    && span.start <= query.probe.start
                    && span.end >= query.probe.end
            })
    }

    fn finish_completion<T>(
        &mut self,
        items: Candidates,
        site: CompletionSite,
        span: Span,
    ) -> Result<T, Diagnostic> {
        let scope = &mut self.completion.as_mut().unwrap().scope;
        scope.site = site;
        scope.items = items.into_values().collect();
        Err(self.error(span, "editor completion probe"))
    }

    pub(super) fn complete_value(
        &mut self,
        environment: &Environment,
        path: &[String],
        span: Span,
    ) -> Result<Type, Diagnostic> {
        let prefix = qualifier(path);
        let mut items = Candidates::new();
        for (spelling, trait_name) in &self.trait_scope {
            let definition = &self.traits[trait_name];
            for (name, ty) in &definition.methods {
                add(
                    &mut items,
                    &format!("{spelling}.{name}"),
                    &prefix,
                    CompletionKind::Method,
                    self.trait_method_locations
                        .get(trait_name)
                        .and_then(|locations| locations.get(name)),
                    || Some(ty.to_string()),
                );
            }
        }
        for (name, scheme) in environment {
            let ty = self.resolve(&scheme.ty);
            add(
                &mut items,
                name,
                &prefix,
                value_kind(scheme, &ty),
                scheme.definition.as_ref(),
                || Some(ty.to_string()),
            );
        }
        for name in self.macros.keys() {
            add(
                &mut items,
                name,
                &prefix,
                CompletionKind::Function,
                None,
                || Some("foreign macro".into()),
            );
        }
        self.finish_completion(items, CompletionSite::Value, span)
    }

    pub(super) fn complete_type(
        &mut self,
        path: &[String],
        span: Span,
    ) -> Result<Type, Diagnostic> {
        let mut items = Candidates::new();
        let prefix = qualifier(path);
        for ty in crate::stdlib::BUILTIN_TYPES {
            add(
                &mut items,
                ty.name,
                &prefix,
                CompletionKind::Type,
                None,
                || None,
            );
        }
        for (name, qualified) in &self.type_scope {
            add(
                &mut items,
                name,
                &prefix,
                CompletionKind::Type,
                self.type_definitions.get(qualified),
                || Some(self.nominal_detail(qualified, name, CompletionKind::Type)),
            );
        }
        for (spelling, trait_name) in &self.trait_scope {
            for name in self.traits[trait_name].associated.keys() {
                add(
                    &mut items,
                    &format!("{spelling}.{name}"),
                    &prefix,
                    CompletionKind::Type,
                    None,
                    || None,
                );
            }
        }
        self.finish_completion(items, CompletionSite::Type, span)
    }

    pub(super) fn complete_trait<T>(
        &mut self,
        path: &[String],
        span: Span,
    ) -> Result<T, Diagnostic> {
        let mut items = Candidates::new();
        let prefix = qualifier(path);
        for (name, qualified) in &self.trait_scope {
            add(
                &mut items,
                name,
                &prefix,
                CompletionKind::Trait,
                self.trait_definitions.get(qualified),
                || Some(self.nominal_detail(qualified, name, CompletionKind::Trait)),
            );
        }
        self.finish_completion(items, CompletionSite::Trait, span)
    }

    pub(super) fn complete_field(
        &mut self,
        environment: &Environment,
        expression: &Expr,
        value: &Expr,
        annotations: &mut AnnotationVariables,
    ) -> Result<Type, Diagnostic> {
        if let Some(path) = expression.value_path() {
            let prefix = qualifier(&path);
            if environment.keys().any(|name| name.starts_with(&prefix))
                || self
                    .trait_scope
                    .keys()
                    .any(|name| prefix.strip_suffix(".") == Some(name) || name.starts_with(&prefix))
            {
                return self.complete_value(environment, &path, expression.span);
            }
            if !(1..path.len()).any(|length| environment.contains_key(&path[..length].join("."))) {
                return self.complete_value(environment, &path, expression.span);
            }
        }
        self.completion.as_mut().unwrap().scope.site = CompletionSite::Field;
        let subject = self.expression(environment, value, annotations)?;
        let resolved = self.resolve(&subject);
        let mut inner = &resolved;
        while let Type::Named { name, arguments } = inner {
            if name != "@ref" {
                break;
            }
            inner = &arguments[0];
        }
        let mut items = Candidates::new();
        if let Type::Named { name, .. } = inner
            && self.types.get(name).is_some_and(|ty| ty.fields.is_some())
        {
            for (field, ty) in self.record_fields(inner) {
                if self.record_access(name, &field, expression.span).is_ok() {
                    add(
                        &mut items,
                        &field.name,
                        "",
                        CompletionKind::Field,
                        None,
                        || Some(ty.to_string()),
                    );
                }
            }
        }
        self.finish_completion(items, CompletionSite::Field, expression.span)
    }
}
