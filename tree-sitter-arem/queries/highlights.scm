(line_comment) @comment
(block_comment) @comment
(documentation_comment) @comment.documentation

(number) @number
(string) @string
(character) @string
(boolean) @boolean
(unit) @constant.builtin
(type_variable) @type
(wildcard_pattern) @variable.builtin

[
  "let"
  "let*"
  "async"
  "await"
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
  "safe"
  "unsafe"
  "opaque"
  "pub"
  "public"
  "lifetime"
  "fun"
  "once"
  "if"
  "then"
  "else"
  "match"
  "with"
  "when"
  "as"
] @keyword

["open" "unopen"] @keyword
["=" "->" "+" "-" "*" "/" "<" ">" "<=" ">=" "<>" "&&" "||" "&" "|"] @operator
["(" ")" "{" "}" "[" "]"] @punctuation.bracket
["." "," ";" ";;" ":"] @punctuation.delimiter

(import_declaration module: (path (identifier) @module))
(type_declaration name: (identifier) @type)
(trait_declaration name: (identifier) @type)
(type_name name: (path (identifier) @type .))
(trait_bound trait: (path (identifier) @type .))
(variant name: (identifier) @constructor)
(constructor_pattern constructor: (path (identifier) @constructor .))

(binding name: (identifier) @variable)
(binding name: (identifier) @function parameter: (_))
(binding parameter: (identifier) @variable.parameter)
(method_signature name: (identifier) @function)
(foreign_function name: (identifier) @function)
(foreign_macro name: (identifier) @function)
(derive_attribute "derive" @keyword)
(test_declaration name: (identifier) @function)
(field_expression field: (identifier) @property)
(field_declaration name: (identifier) @property)
(record_field name: (identifier) @property)
(pattern_field name: (identifier) @property)
