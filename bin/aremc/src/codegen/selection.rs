//! Join branches with distinct native Rust types using an inline enum.
use super::*;

#[derive(Clone, Copy)]
pub(super) enum Selection<'a> {
    Io,
    Callable(&'a Type),
}

impl Selection<'_> {
    pub(super) fn branch(self, body: String, index: usize, count: usize) -> String {
        let body = match self {
            Self::Io => body,
            Self::Callable(_) => format!("super::__arem_choice::Callable({body})"),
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
        if !callables::supports_callable_result(ty) {
            return Err(error(
                span,
                "runtime-selected library callables require a supported one- or two-stage signature without callable data or borrowed results",
            ));
        }
        self.check_local_callable(ty, span)?;
        Ok(Some(Selection::Callable(ty)))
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
            Selection::Callable(ty) => {
                self.uses_callable_selection = true;
                self.selected_callable(ty, choice, span)
            }
        }
    }

    fn selected_callable(
        &mut self,
        ty: &Type,
        choice: &str,
        span: Span,
    ) -> Result<String, Diagnostic> {
        let (input, output, once) = ty.callable_parts().expect("checked selected stage");
        let argument_type = self.native_type(input, span)?;
        let selected = self.local();
        let argument = self.local();
        let returns_stage = output.callable_parts().is_some();
        let (method, receiver) = match (returns_stage, once) {
            (false, false) => ("Call::call", format!("&{selected}")),
            (false, true) => ("CallOnce::call_once", selected.clone()),
            (true, false) => ("CallStage::call_stage", format!("&{selected}")),
            (true, true) => ("CallStageOnce::call_stage_once", selected.clone()),
        };
        let call = format!("super::__arem_choice::{method}({receiver}, {argument})");
        let body = if returns_stage {
            self.selected_callable(output, &call, span)?
        } else {
            call
        };
        Ok(format!(
            "{{ let {selected} = {choice}; move |{argument}: {argument_type}| {{ {body} }} }}"
        ))
    }
}
