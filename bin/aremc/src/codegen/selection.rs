//! Join branches with distinct native Rust types using an inline enum.
use super::*;

#[derive(Clone, Copy)]
pub(super) enum Selection<'a> {
    Io,
    Callable { argument: &'a Type, once: bool },
}

impl Selection<'_> {
    pub(super) fn branch(self, body: String, index: usize, count: usize) -> String {
        let body = match self {
            Self::Io => body,
            Self::Callable { .. } => format!("super::__arem_choice::Callable({body})"),
        };
        choice_branch(body, index, count)
    }
}

fn choice_branch(body: String, index: usize, count: usize) -> String {
    if count == 1 {
        return body;
    }
    // A balanced sum keeps the nesting depth logarithmic for wide matches.
    let middle = count / 2;
    let (variant, inner) = if index < middle {
        ("Left", choice_branch(body, index, middle))
    } else {
        ("Right", choice_branch(body, index - middle, count - middle))
    };
    format!("super::__arem_choice::Choice::{variant}({inner})")
}

impl<'a> Generator<'a> {
    pub(super) fn selection(&self, span: Span) -> Result<Option<Selection<'a>>, Diagnostic> {
        let ty = &self.expression_types[&span];
        if io::action_result(ty).is_some() {
            return Ok(Some(Selection::Io));
        }
        if ty.callable_parts().is_none() {
            return Ok(None);
        }
        let Some((argument, _, once)) = callables::single_callable(ty) else {
            return Err(error(
                span,
                "runtime-selected library callables require a single-stage signature without callable data or borrowed results",
            ));
        };
        self.check_local_callable(ty, span)?;
        Ok(Some(Selection::Callable { argument, once }))
    }

    pub(super) fn selected(
        &mut self,
        selection: Selection<'_>,
        choice: &str,
        span: Span,
    ) -> Result<String, Diagnostic> {
        match selection {
            Selection::Io => {
                self.io_support = io::Support::Selection;
                Ok(format!("super::__arem_io::selected({choice})"))
            }
            Selection::Callable { argument, once } => {
                self.uses_callable_selection = true;
                let argument_type = self.native_type(argument, span)?;
                let selected = self.local();
                let argument = self.local();
                let call = if once {
                    format!("CallOnce::call_once({selected}, {argument})")
                } else {
                    format!("Call::call(&{selected}, {argument})")
                };
                Ok(format!(
                    "{{ let {selected} = {choice}; move |{argument}: {argument_type}| \
                     super::__arem_choice::{call} }}"
                ))
            }
        }
    }
}
