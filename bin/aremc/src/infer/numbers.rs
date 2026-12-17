use super::*;
use crate::numeric::{self, NumericLiteral, NumericType};

pub(super) struct LiteralUse {
    pub literal: NumericLiteral,
    pub ty: Type,
    pub span: Span,
}

impl Inferencer {
    pub(super) fn numeric_literal(
        &mut self,
        literal: &NumericLiteral,
        span: Span,
    ) -> Result<Type, Diagnostic> {
        let ty = literal
            .suffix()
            .map_or_else(|| self.fresh(), |ty| Type::named(ty.name()));
        self.restrict_numeric(&ty, literal.mask(), span)?;
        self.numeric_literals.push(LiteralUse {
            literal: literal.clone(),
            ty: ty.clone(),
            span,
        });
        Ok(ty)
    }

    pub(super) fn restrict_numeric(
        &mut self,
        ty: &Type,
        allowed: u16,
        span: Span,
    ) -> Result<(), Diagnostic> {
        match self.resolve(ty) {
            projected if traits::is_projection(&projected) => {
                self.projected_numbers.push((projected, allowed, span));
                Ok(())
            }
            Type::Variable(id) => {
                let mask = self
                    .numeric_constraints
                    .get(&id)
                    .copied()
                    .unwrap_or(numeric::NUMBERS)
                    & allowed;
                if mask == 0 {
                    return Err(self.error(span, "type mismatch: incompatible numeric types (integer/float or signedness mismatch)"));
                }
                self.numeric_constraints.insert(id, mask);
                Ok(())
            }
            Type::Named { name, arguments }
                if arguments.is_empty()
                    && NumericType::from_name(&name).is_some_and(|ty| ty.mask() & allowed != 0) =>
            {
                Ok(())
            }
            other => Err(self.error(
                span,
                format!("type mismatch: expected a compatible numeric type, found {other}"),
            )),
        }
    }

    pub(super) fn numeric_binding(
        &mut self,
        id: u32,
        ty: &Type,
        span: Span,
    ) -> Result<(), Diagnostic> {
        if let Some(mask) = self.numeric_constraints.get(&id).copied() {
            self.restrict_numeric(ty, mask, span)?;
        }
        Ok(())
    }

    pub(super) fn default_numeric_variables(&mut self, variables: &BTreeSet<u32>) {
        for variable in variables {
            let Type::Variable(id) = self.resolve(&Type::Variable(*variable)) else {
                continue;
            };
            if let Some(mask) = self.numeric_constraints.get(&id) {
                let default = if mask & NumericType::I32.mask() != 0 {
                    NumericType::I32
                } else if mask & NumericType::F64.mask() != 0 {
                    NumericType::F64
                } else {
                    numeric::TYPES
                        .into_iter()
                        .find(|ty| ty.mask() & mask != 0)
                        .expect("nonempty numeric constraint")
                };
                self.substitutions.insert(id, Type::named(default.name()));
            }
        }
    }

    pub(super) fn finish_numbers(&mut self) -> Result<(), Diagnostic> {
        self.default_numeric_variables(&self.numeric_constraints.keys().copied().collect());
        // Report invalid concrete operator/trait obligations before secondary
        // numeric constraints on their associated outputs obscure the cause.
        for obligation in &self.obligations {
            self.predicate_is_satisfied(&obligation.predicate, obligation.span)?;
        }
        for (ty, mask, span) in std::mem::take(&mut self.projected_numbers) {
            let resolved = self.resolve(&ty);
            if traits::is_projection(&resolved) {
                return Err(self.error(span, "numeric operations on generic associated projections require numeric trait constraints, which are not implemented yet"));
            }
            self.restrict_numeric(&resolved, mask, span)?;
        }
        for usage in std::mem::take(&mut self.numeric_literals) {
            let Type::Named { name, .. } = self.resolve(&usage.ty) else {
                unreachable!("defaulted numeric literal")
            };
            let ty = NumericType::from_name(&name).expect("constrained numeric type");
            usage
                .literal
                .rust_literal(ty)
                .map_err(|message| self.error(usage.span, message))?;
        }
        Ok(())
    }
}
