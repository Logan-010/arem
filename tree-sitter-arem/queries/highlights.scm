(line_comment) @comment
(block_comment) @comment
(documentation_comment) @comment.documentation

(number) @number
(string) @string
(escape_sequence) @string.escape
(character) @character
(boolean) @boolean
(unit) @constant.builtin
(type_variable) @type.variable
(generic_parameter "lifetime" name: (type_variable) @label)
(borrowed_type lifetime: (type_variable) @label)
(wildcard_pattern) @variable.builtin

[
  "let"
  "rec"
  "and"
  "in"
  "test"
  "type"
  "of"
  "trait"
  "impl"
  "for"
  "foreign"
  "rust"
  "macro"
  "pure"
  "opaque"
  "pub"
  "public"
  "lifetime"
  "fun"
  "once"
  "as"
] @keyword

["open" "unopen"] @keyword.import
["if" "then" "else" "match" "when"] @keyword.conditional
(match_expression "with" @keyword.conditional)
(record_expression "with" @keyword)
["let*" "async" "await"] @keyword.coroutine
(nested_bind_keyword) @keyword.coroutine
"unsafe" @keyword.modifier
["=" "->" "+" "-" "*" "/" "<" ">" "<=" ">=" "<>" "&&" "||" "&" "|"] @operator
["(" ")" "{" "}" "[" "]"] @punctuation.bracket
["." "," ";" ";;" ":"] @punctuation.delimiter
(type_arguments ["<" ">"] @punctuation.bracket)
(type_parameters ["<" ">"] @punctuation.bracket)
(generic_parameters ["<" ">"] @punctuation.bracket)
(trait_bound ["<" ">"] @punctuation.bracket)
(variant_list "|" @punctuation.delimiter)
(match_expression "|" @punctuation.delimiter)

(import_declaration module: (path (identifier) @module))
(import_selector name: (identifier) @variable)
(import_selector constructor: (identifier) @constructor)
(import_selector name: (identifier) @type "(")
(type_declaration name: (identifier) @type)
(trait_declaration name: (identifier) @type)
(associated_type name: (identifier) @type)
(associated_type_argument name: (identifier) @type)
(path (identifier) @module ".")
(type_name name: (path (identifier) @type .))
((type_name name: (path . (identifier) @type.builtin .))
 (#any-of? @type.builtin
  "Unit" "Bool" "Char" "Str" "String"
  "U8" "U16" "U32" "U64" "I8" "I16" "I32" "I64" "F32" "F64"
  "FnOnce" "Self"))
(trait_bound trait: (path (identifier) @type .))
(variant name: (identifier) @constructor)
(constructor_pattern constructor: (path (identifier) @constructor .))
(qualified_path (identifier) @module ".")
(qualified_path (identifier) @constructor .)
((pattern_name (identifier) @constructor)
 (#match? @constructor "^[A-Z]"))
((pattern_name (identifier) @variable)
 (#match? @variable "^[a-z_]"))
(alias_pattern name: (identifier) @variable)

(binding name: (identifier) @variable)
(binding name: (identifier) @function parameter: (_))
(binding name: (identifier) @function value: (function_expression))
(binding parameter: (identifier) @variable.parameter)
((binding parameter: (annotated_pattern (pattern_name (identifier) @variable.parameter)))
 (#match? @variable.parameter "^[a-z_]"))
((binding parameter: (tuple_pattern (pattern_name (identifier) @variable.parameter)))
 (#match? @variable.parameter "^[a-z_]"))
((binding parameter: (annotated_pattern (tuple_pattern (pattern_name (identifier) @variable.parameter))))
 (#match? @variable.parameter "^[a-z_]"))
(function_expression parameter: (identifier) @variable.parameter)
((function_expression parameter: (annotated_pattern (pattern_name (identifier) @variable.parameter)))
 (#match? @variable.parameter "^[a-z_]"))
((function_expression parameter: (tuple_pattern (pattern_name (identifier) @variable.parameter)))
 (#match? @variable.parameter "^[a-z_]"))
(let_bind_expression pattern: (identifier) @variable)
(method_signature name: (identifier) @function.method)
(method_definition (binding name: (identifier) @function.method))
(foreign_function name: (identifier) @function)
(foreign_macro name: (identifier) @function.macro)
(derive_attribute ["#" "derive"] @attribute)
(rust_attribute ["#" "rust"] @attribute)
(test_declaration name: (identifier) @function)
(field_expression field: (identifier) @property)
((field_expression object: (identifier) @module)
 (#match? @module "^[A-Z]"))
((field_expression field: (identifier) @constructor)
 (#match? @constructor "^[A-Z]"))
((application function: (identifier) @function.call)
 (#match? @function.call "^[a-z_]"))
((application function: (identifier) @constructor)
 (#match? @constructor "^[A-Z]"))
((application function: (field_expression field: (identifier) @function.call))
 (#match? @function.call "^[a-z_]"))
(field_declaration name: (identifier) @property)
(record_field name: (identifier) @property)
(pattern_field name: (identifier) @property)
