/// <reference types="tree-sitter-cli/dsl" />

const separated = (rule, by) => seq(rule, repeat(seq(by, rule)));
const fields = (rule) => optional(seq(separated(rule, choice(",", ";")), optional(choice(",", ";"))));

module.exports = grammar({
  name: "arem",
  word: ($) => $.identifier,
  extras: ($) => [/\s/, $.line_comment, $.block_comment, $.documentation_comment],
  externals: ($) => [$.block_comment, $.documentation_comment, $._line_test, $._foreign_pure],
  conflicts: ($) => [[$.binding, $.path], [$._atom, $.record_field]],

  rules: {
    source_file: ($) => repeat(choice($._declaration, seq(";;", optional(alias($._inline_test, $.test_declaration))))),
    _declaration: ($) => choice(
      $.import_declaration, $.let_declaration, $.test_declaration, $.type_declaration,
      $.trait_declaration, $.implementation, $.foreign_function, $.foreign_macro,
    ),

    import_declaration: ($) => seq(
      choice(seq("open", optional("public"), optional("rust")), "unopen"),
      field("module", $.path),
      optional(seq("(", separated($.import_selector, ","), ")")),
    ),
    import_selector: ($) => seq(
      field("name", $.identifier),
      optional(seq("(", separated(field("constructor", $.identifier), ","), ")")),
    ),

    let_declaration: ($) => seq(optional("pub"), $._let_group),
    _let_group: ($) => seq("let", choice($.binding, seq("rec", separated($.binding, "and")))),
    binding: ($) => seq(
      optional("async"),
      field("name", $.identifier),
      optional($.generic_parameters),
      repeat(field("parameter", $._parameter)),
      optional(seq(":", field("type", $._type))),
      "=",
      field("value", $._expression),
    ),
    test_declaration: ($) => seq(alias($._line_test, "test"), $._test_body),
    _inline_test: ($) => seq("test", $._test_body),
    _test_body: ($) => seq(field("name", $.identifier), "=", field("body", $._expression)),

    type_declaration: ($) => choice(
      seq(optional("pub"), "foreign", "type", field("name", $.identifier), optional($.generic_parameters), "=", "rust", $.string),
      seq(repeat(choice($.rust_attribute, $.derive_attribute)), optional("pub"), optional("opaque"),
        "type", field("name", $.identifier), optional($.generic_parameters), "=",
        choice($.variant_list, seq($.record_type, optional(";")))),
    ),
    derive_attribute: ($) => seq("#", "[", "derive", "(", separated($.string, ","), ")", "]"),
    rust_attribute: ($) => seq("#", "[", "rust", "(", $.string, optional(seq(",", $.string)), ")", "]"),
    variant_list: ($) => seq(optional("|"), separated($.variant, "|")),
    variant: ($) => seq(repeat($.rust_attribute), field("name", $.identifier), optional(seq("of", field("payload", $._type)))),
    record_type: ($) => seq("{", fields($.field_declaration), "}"),
    field_declaration: ($) => seq(
      repeat($.rust_attribute), optional("pub"), field("name", $.identifier), ":", field("type", $._type),
      optional(seq("+", field("environment", $.type_variable))),
    ),

    trait_declaration: ($) => seq(
      optional("pub"),
      choice(
        seq("trait", field("name", $.identifier), optional($.type_parameters)),
        seq(alias($._foreign_pure, "pure"), "foreign", "trait", field("name", $.identifier), optional($.type_parameters), "=", "rust", $.string),
      ),
      "{", repeat(seq(choice($.associated_type, $.method_signature), optional(";"))), "}",
    ),
    associated_type: ($) => seq("type", field("name", $.identifier), optional($.type_parameters)),
    method_signature: ($) => seq(
      "let", field("name", $.identifier), ":", field("type", $._type),
      optional(seq("=", "rust", $.string)),
    ),
    implementation: ($) => seq(
      optional("foreign"), "impl", optional($.type_parameters), field("trait", $.type_name),
      "for", field("target", $._type),
      "{", repeat(seq(choice($.associated_type_binding, $.method_definition), optional(";"))), "}",
    ),
    associated_type_binding: ($) => seq($.associated_type, "=", field("value", $._type)),
    method_definition: ($) => seq("let", optional("rec"), $.binding),
    foreign_function: ($) => seq(
      choice(seq(optional("pub"), optional(alias($._foreign_pure, "pure")), "foreign"), seq("foreign", "async")),
      field("name", choice($.identifier, alias("pure", $.identifier), alias("safe", $.identifier))),
      optional($.generic_parameters), ":", field("type", $._type), "=", "rust", $.string,
    ),
    foreign_macro: ($) => seq(
      "foreign", optional("pure"), "macro",
      field("name", $.identifier), "=", "rust", $.string,
    ),

    type_parameters: ($) => seq("<", separated($.type_variable, ","), ">"),
    generic_parameters: ($) => seq("<", separated($.generic_parameter, ","), ">"),
    generic_parameter: ($) => seq(
      optional("lifetime"), field("name", $.type_variable),
      optional(seq(":", separated(choice($.type_variable, $.trait_bound), "+"))),
    ),
    trait_bound: ($) => seq(
      field("trait", $.path),
      optional(seq("<", separated(choice($._type, $.associated_type_argument), ","), ">")),
    ),
    associated_type_argument: ($) => seq(field("name", $.identifier), "=", field("type", $._type)),
    _type: ($) => choice($._type_atom, $.function_type, $.product_type),
    _type_atom: ($) => choice($.type_name, $.type_variable, $.borrowed_type, $.parenthesized_type),
    type_name: ($) => seq(field("name", $.path), optional($.type_arguments)),
    type_arguments: ($) => seq("<", separated($._type, ","), ">"),
    function_type: ($) => prec.right(1, seq(field("argument", $._type), "->", field("result", $._type))),
    product_type: ($) => prec.left(2, seq(field("left", $._type), "*", field("right", $._type))),
    borrowed_type: ($) => prec.right(seq("&", optional(field("lifetime", $.type_variable)), field("type", $._type_atom))),
    parenthesized_type: ($) => seq("(", $._type, ")"),

    _parameter: ($) => choice(prec(1, $.identifier), $.wildcard_pattern, $.unit, $.parenthesized_pattern, $.tuple_pattern, $.annotated_pattern),
    _pattern: ($) => choice($._single_pattern, $.alternative_pattern),
    _single_pattern: ($) => choice($._pattern_atom, $.constructor_pattern, $.alias_pattern),
    _pattern_atom: ($) => choice(
      $.pattern_name, $.qualified_path, $.wildcard_pattern, $._literal, $.negative_pattern,
      $.record_pattern, $.parenthesized_pattern, $.tuple_pattern, $.annotated_pattern,
    ),
    pattern_name: ($) => $.identifier,
    constructor_pattern: ($) => seq(field("constructor", $.path), field("payload", $._pattern_atom)),
    alias_pattern: ($) => prec.right(seq(field("name", $.identifier), "as", field("pattern", $._single_pattern))),
    alternative_pattern: ($) => prec.left(seq($._single_pattern, repeat1(seq("|", $._single_pattern)))),
    negative_pattern: ($) => seq("-", $.number),
    wildcard_pattern: () => "_",
    record_pattern: ($) => seq("{", fields($.pattern_field), "}"),
    pattern_field: ($) => seq(field("name", $.identifier), "=", field("pattern", $._pattern)),
    parenthesized_pattern: ($) => seq("(", $._pattern, ")"),
    _tuple_pattern: ($) => seq($._pattern, repeat1(seq(",", $._pattern))),
    tuple_pattern: ($) => seq("(", $._tuple_pattern, ")"),
    annotated_pattern: ($) => seq(
      "(", choice($._pattern, alias($._tuple_pattern, $.tuple_pattern)), ":", field("type", $._type), ")",
    ),

    _expression: ($) => choice(
      $._argument, $.binary_expression, $.application, $.unary_expression, $.dereference_expression,
      $.if_expression, $.function_expression, $.let_expression, $.let_bind_expression, $.match_expression,
    ),
    _argument: ($) => choice($._atom, $.borrow_expression),
    _atom: ($) => choice(
      $.identifier, $._literal, $.field_expression, $.record_expression,
      $.parenthesized_expression, $.tuple_expression, $.annotated_expression,
      $.async_expression, $.await_expression, $.unsafe_expression,
    ),
    async_expression: ($) => seq("async", "(", field("body", $._expression), ")"),
    await_expression: ($) => seq("await", "(", field("future", $._expression), ")"),
    unsafe_expression: ($) => seq("unsafe", field("body", choice(
      $.parenthesized_expression, $.tuple_expression, $.annotated_expression, $.unit,
    ))),
    application: ($) => prec.left(90, seq(field("function", $._expression), field("argument", $._argument))),
    field_expression: ($) => prec.left(100, seq(field("object", $._atom), ".", field("field", $.identifier))),
    borrow_expression: ($) => prec.right(91, seq("&", field("operand", $._reference_operand))),
    dereference_expression: ($) => prec.right(91, seq("*", field("operand", $._reference_operand))),
    _reference_operand: ($) => choice($._atom, $.borrow_expression, $.dereference_expression),
    unary_expression: ($) => prec.right(80, seq(field("operator", choice("+", "-")), field("operand", $._expression))),
    binary_expression: ($) => choice(
      ...[
        [10, "||"], [20, "&&"],
      ].map(([precedence, operator]) => prec.right(precedence, seq(
        field("left", $._expression), field("operator", operator), field("right", $._expression),
      ))),
      ...[
        [30, choice("=", "<>", "<", ">", "<=", ">=")], [50, choice("+", "-")], [60, choice("*", "/")],
      ].map(([precedence, operator]) => prec.left(precedence, seq(
        field("left", $._expression), field("operator", operator), field("right", $._expression),
      ))),
    ),
    parenthesized_expression: ($) => seq("(", $._expression, ")"),
    _tuple_expression: ($) => seq($._expression, repeat1(seq(",", $._expression))),
    tuple_expression: ($) => seq("(", $._tuple_expression, ")"),
    annotated_expression: ($) => seq(
      "(", field("value", choice($._expression, alias($._tuple_expression, $.tuple_expression))),
      ":", field("type", $._type), ")",
    ),
    record_expression: ($) => seq("{", optional(seq(field("base", $._expression), "with")), fields($.record_field), "}"),
    record_field: ($) => seq(field("name", $.identifier), optional(seq("=", field("value", $._expression)))),
    if_expression: ($) => prec.right(seq(
      "if", field("condition", $._expression), "then", field("consequence", $._expression),
      "else", field("alternative", $._expression),
    )),
    function_expression: ($) => prec.right(seq(
      "fun",
      choice(
        seq("once", repeat1(field("parameter", $._parameter))),
        field("parameter", alias("once", $.identifier)),
        repeat1(field("parameter", $._parameter)),
      ),
      "->", field("body", $._expression),
    )),
    let_expression: ($) => prec.right(seq(
      choice($._let_group, seq("let", $.pattern_binding)), "in", field("body", $._expression),
    )),
    pattern_binding: ($) => seq(
      field("pattern", choice(
        $.parenthesized_pattern, $.tuple_pattern, $.annotated_pattern, $.record_pattern,
        $.wildcard_pattern, $._literal, $.negative_pattern, $.alias_pattern, $.alternative_pattern,
      )),
      "=", field("value", $._expression),
    ),
    let_bind_expression: ($) => prec.right(seq(
      choice("let*", $.nested_bind_keyword),
      field("pattern", $._parameter), "=", field("action", $._expression), "in", field("body", $._expression),
    )),
    nested_bind_keyword: (_) => token(/let\*{2,}/),
    match_expression: ($) => prec.right(seq(
      "match", field("value", $._expression), "with", optional("|"), separated($.match_arm, "|"),
    )),
    match_arm: ($) => seq(
      field("pattern", $._pattern), optional(seq("when", field("guard", $._expression))),
      "->", field("body", $._expression),
    ),

    path: ($) => separated($.identifier, "."),
    qualified_path: ($) => seq($.identifier, repeat1(seq(".", $.identifier))),
    identifier: () => /[A-Za-z_][A-Za-z0-9_']*/,
    type_variable: () => /'[a-z_][A-Za-z0-9_']*/,
    _literal: ($) => choice($.number, $.string, $.character, $.boolean, $.unit),
    number: () => token(choice(
      /[0-9][0-9_]*(\.[0-9][0-9_]*)?([eE][+-]?[0-9_]*[0-9][0-9_]*)?([f](32|64))?/,
      /[0-9][0-9_]*[iu](8|16|32|64)/,
    )),
    string: ($) => seq(
      '"',
      repeat(choice(token.immediate(prec(1, /[^"\\]+/)), $.escape_sequence)),
      token.immediate('"'),
    ),
    escape_sequence: () => token.immediate(/\\[nrtb\\"' ]/),
    character: ($) => seq(
      token(prec(1, "'")),
      choice(token.immediate(prec(1, /[^\\]/)), $.escape_sequence),
      token.immediate("'"),
    ),
    boolean: () => choice("true", "false"),
    unit: () => seq("(", ")"),
    line_comment: () => token(seq("--", /[^\r\n]*/)),
  },
});
