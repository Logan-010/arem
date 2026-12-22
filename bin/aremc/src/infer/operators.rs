//! Operator syntax adds ordinary Core predicates. Only primitive numeric/literal
//! inference uses homogeneous numeric relationships; projections stay non-injective.
use super::*;

impl Inferencer {
    fn weak_number(&self, ty: &Type) -> bool {
        matches!(self.resolve(ty), Type::Variable(id) if self.numeric_constraints.contains_key(&id))
    }

    fn primitive_number(&self, ty: &Type) -> bool {
        matches!(self.resolve(ty), Type::Named { name, arguments } if arguments.is_empty() && crate::numeric::NumericType::from_name(&name).is_some())
    }

    fn explicit_variable(&self, ty: &Type) -> bool {
        let resolved = self.resolve(ty);
        self.explicit_type_scope
            .values()
            .any(|ty| self.resolve(ty) == resolved)
    }

    fn primitive_operands(
        &mut self,
        left: &Type,
        right: &Type,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let numeric = |ty: &Type| self.weak_number(ty) || self.primitive_number(ty);
        let variable = |ty: &Type| {
            matches!(self.resolve(ty), Type::Variable(_)) && !self.explicit_variable(ty)
        };
        // Unannotated literal-driven arithmetic keeps its weak primitive type
        // until module-boundary defaulting. Explicit generic bounds are universal.
        if (numeric(left) && numeric(right))
            || (self.weak_number(left) && variable(right))
            || (self.weak_number(right) && variable(left))
        {
            self.unify(left, right, span)?;
        }
        Ok(())
    }

    pub(super) fn operator_type(
        &mut self,
        operator: &str,
        left: Type,
        right: Option<Type>,
        span: Span,
    ) -> Result<Type, Diagnostic> {
        let trait_name =
            crate::operators::trait_name(operator, right.is_none()).expect("checked operator");
        let mut left = self.resolve(&left);
        let mut right = right.map(|ty| self.resolve(&ty));
        let arithmetic = matches!(operator, "+" | "-" | "*" | "/");
        if !arithmetic {
            // Rust provides PartialEq/PartialOrd blanket implementations for
            // equally shared operands; no owned value is cloned or consumed.
            while let (
                Type::Named {
                    name: a,
                    arguments: aa,
                },
                Some(Type::Named {
                    name: b,
                    arguments: bb,
                }),
            ) = (&left, &right)
            {
                if a != "@ref" || b != "@ref" {
                    break;
                }
                let inner_left = aa[0].clone();
                let inner_right = bb[0].clone();
                left = inner_left;
                right = Some(inner_right);
            }
        }
        if let Some(right) = &right {
            self.primitive_operands(&left, right, span)?;
        } else if self.weak_number(&left) {
            self.restrict_numeric(&left, crate::numeric::NEGATABLE, span)?;
        }
        let arguments = right.into_iter().collect::<Vec<_>>();
        let primitive = (self.weak_number(&left) || self.primitive_number(&left))
            && arguments
                .iter()
                .all(|ty| self.resolve(ty) == self.resolve(&left));
        self.obligations.push(traits::Obligation {
            predicate: Predicate {
                trait_name: trait_name.into(),
                arguments: arguments.clone(),
                self_type: left.clone(),
                associated: Default::default(),
            },
            span,
        });
        Ok(if arithmetic {
            if primitive {
                self.resolve(&left)
            } else {
                self.resolve(&Type::Named {
                    name: traits::projection_name(trait_name, "Output"),
                    arguments: std::iter::once(left).chain(arguments).collect(),
                })
            }
        } else {
            Type::named("Bool")
        })
    }

    /// Native primitive arithmetic has known homogeneous inputs/outputs. Use that
    /// fact only when all inputs already carry primitive/literal numeric types;
    /// never infer arbitrary Self/operand types from an associated output.
    pub(super) fn primitive_output_context(
        &mut self,
        projection: &Type,
        expected: &Type,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let Type::Named { name, arguments } = projection else {
            return Ok(());
        };
        let Some((trait_name, "Output")) = traits::projection_parts(name) else {
            return Ok(());
        };
        if !crate::operators::is_operator_trait(trait_name)
            || !self.primitive_number(expected)
            || !arguments
                .iter()
                .all(|ty| self.weak_number(ty) || self.primitive_number(ty))
        {
            return Ok(());
        }
        let candidate = vec![expected.clone(); arguments.len()];
        if self.expand_projection(name, &candidate).as_ref() == Some(expected) {
            for argument in arguments {
                self.unify(argument, expected, span)?;
            }
        }
        Ok(())
    }
}
