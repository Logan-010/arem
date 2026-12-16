//! Shared concrete numeric types, literal validation, and native Rust spellings.

/// Call the native Rust trait method so primitive arithmetic inherits the host's
/// overflow-check setting. Unlike a literal-only Rust operator expression, a
/// trait call is not rejected by rustc's constant-overflow/division lints: Arem
/// expressions are evaluated at runtime, including strict initializers.
pub(crate) fn rust_arithmetic(operator: &str, left: &str, right: &str) -> Option<String> {
    let method = match operator {
        "+" => "Add::add",
        "-" => "Sub::sub",
        "*" => "Mul::mul",
        "/" => "Div::div",
        _ => return None,
    };
    Some(format!("::core::ops::{method}({left}, {right})"))
}

pub(crate) fn rust_negation(operand: &str) -> String {
    format!("::core::ops::Neg::neg({operand})")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum NumericType {
    U64,
    U32,
    U16,
    U8,
    I64,
    I32,
    I16,
    I8,
    F64,
    F32,
}

pub const TYPES: [NumericType; 10] = [
    NumericType::U64,
    NumericType::U32,
    NumericType::U16,
    NumericType::U8,
    NumericType::I64,
    NumericType::I32,
    NumericType::I16,
    NumericType::I8,
    NumericType::F64,
    NumericType::F32,
];

impl NumericType {
    pub fn name(self) -> &'static str {
        match self {
            Self::U64 => "U64",
            Self::U32 => "U32",
            Self::U16 => "U16",
            Self::U8 => "U8",
            Self::I64 => "I64",
            Self::I32 => "I32",
            Self::I16 => "I16",
            Self::I8 => "I8",
            Self::F64 => "F64",
            Self::F32 => "F32",
        }
    }
    pub fn rust(self) -> &'static str {
        match self {
            Self::U64 => "u64",
            Self::U32 => "u32",
            Self::U16 => "u16",
            Self::U8 => "u8",
            Self::I64 => "i64",
            Self::I32 => "i32",
            Self::I16 => "i16",
            Self::I8 => "i8",
            Self::F64 => "f64",
            Self::F32 => "f32",
        }
    }
    pub fn from_name(name: &str) -> Option<Self> {
        TYPES.into_iter().find(|ty| ty.name() == name)
    }
    pub fn from_suffix(suffix: &str) -> Option<Self> {
        TYPES.into_iter().find(|ty| ty.rust() == suffix)
    }
    pub fn float(self) -> bool {
        matches!(self, Self::F64 | Self::F32)
    }
    pub fn signed(self) -> bool {
        matches!(self, Self::I64 | Self::I32 | Self::I16 | Self::I8)
    }
    pub fn mask(self) -> u16 {
        1 << self as u8
    }
    fn bits(self) -> u32 {
        match self {
            Self::U64 | Self::I64 | Self::F64 => 64,
            Self::U32 | Self::I32 | Self::F32 => 32,
            Self::U16 | Self::I16 => 16,
            Self::U8 | Self::I8 => 8,
        }
    }
}

pub const INTEGERS: u16 = (1 << 8) - 1;
pub const FLOATS: u16 = (1 << 8) | (1 << 9);
pub const NUMBERS: u16 = INTEGERS | FLOATS;
pub const NEGATABLE: u16 = (0b1111 << 4) | FLOATS;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum NumericLiteral {
    Integer {
        magnitude: u64,
        negative: bool,
        suffix: Option<NumericType>,
    },
    Float {
        digits: String,
        suffix: Option<NumericType>,
    },
}

impl NumericLiteral {
    pub fn integer(magnitude: u64) -> Self {
        Self::Integer {
            magnitude,
            negative: false,
            suffix: None,
        }
    }
    pub fn suffix(&self) -> Option<NumericType> {
        match self {
            Self::Integer { suffix, .. } | Self::Float { suffix, .. } => *suffix,
        }
    }
    pub fn mask(&self) -> u16 {
        match self {
            Self::Integer { negative: true, .. } => INTEGERS & NEGATABLE,
            Self::Integer { .. } => INTEGERS,
            Self::Float { .. } => FLOATS,
        }
    }
    pub fn negated(mut self) -> Self {
        match &mut self {
            Self::Integer { negative, .. } => *negative = !*negative,
            Self::Float { digits, .. } => {
                if digits.starts_with('-') {
                    digits.remove(0);
                } else {
                    digits.insert(0, '-');
                }
            }
        }
        self
    }
    pub fn rust_literal(&self, ty: NumericType) -> Result<String, String> {
        match self {
            Self::Integer {
                magnitude,
                negative,
                ..
            } => {
                if ty.float() || (*negative && !ty.signed()) {
                    return Err(format!("integer literal is not valid for {}", ty.name()));
                }
                let max = if ty.signed() {
                    (1_u64 << (ty.bits() - 1)) - u64::from(!negative)
                } else if ty.bits() == 64 {
                    u64::MAX
                } else {
                    (1_u64 << ty.bits()) - 1
                };
                if *magnitude > max {
                    return Err(format!("numeric literal is out of range for {}", ty.name()));
                }
                Ok(format!(
                    "{}{magnitude}_{}",
                    if *negative { "-" } else { "" },
                    ty.rust()
                ))
            }
            Self::Float { digits, .. } => {
                let value = match ty {
                    NumericType::F32 => {
                        let value = digits
                            .parse::<f32>()
                            .map_err(|_| "invalid floating-point literal".to_owned())?;
                        if !value.is_finite() {
                            return Err("numeric literal is out of range for F32".into());
                        }
                        format!("{value:?}")
                    }
                    NumericType::F64 => {
                        let value = digits
                            .parse::<f64>()
                            .map_err(|_| "invalid floating-point literal".to_owned())?;
                        if !value.is_finite() {
                            return Err("numeric literal is out of range for F64".into());
                        }
                        format!("{value:?}")
                    }
                    _ => {
                        return Err(format!(
                            "floating-point literal is not valid for {}",
                            ty.name()
                        ));
                    }
                };
                Ok(format!("{value}_{}", ty.rust()))
            }
        }
    }
    pub fn coverage_key(&self, ty: NumericType) -> Result<String, String> {
        let rust = self.rust_literal(ty)?;
        // Floating equality identifies negative zero with positive zero.
        Ok(if rust.starts_with("-0.0_") || rust.starts_with("-0_") {
            rust[1..].into()
        } else {
            rust
        })
    }
}
