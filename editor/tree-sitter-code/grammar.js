// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
// The Code language for tree-sitter: what Neovim, Helix and Zed read a file
// with. It follows `src/lexer.rs` and `src/parser.rs`, rule by rule; the test
// in `tests/corpus.rs` holds it to them over every program in `tests/`.
//
// What a parser written this way cannot see stays Code's own to refuse: a
// `break` outside a loop, a field listed twice (`tests/corpus.rs` lists them).

/// A list between brackets: a new line parts two items, and so does a comma
/// that has the next one on its line.
const listed = ($, item) =>
  seq(
    optional($._break),
    optional(
      seq(
        item,
        repeat(seq(choice($._break, seq(optional($._break), ",")), item)),
        optional($._break),
      ),
    ),
  );

// The same, where `…` may come last or stand alone.
const openly_listed = ($, item) =>
  choice(
    seq(
      optional($._break),
      optional(
        seq(
          item,
          repeat(seq(choice($._break, seq(optional($._break), ",")), item)),
          optional(
            seq(
              choice($._break, seq(optional($._break), ",")),
              $.more_fields,
            ),
          ),
          optional($._break),
        ),
      ),
    ),
    seq(optional($._break), $.more_fields, optional($._break)),
  );

const LETTER = "\\p{L}\\p{Nl}_";
const NAME = `[${LETTER}][${LETTER}\\p{N}]*`;

module.exports = grammar({
  name: "code",

  // Written in `src/scanner.c`: what a line's end means depends on the line
  // after it.
  externals: ($) => [
    $._newline,
    $._indent,
    $._dedent,
    $._break,
    $.comment,
    $._blank,
    $.string_content,
    $._recovering,
  ],

  extras: ($) => [/[ \t\r\f\v]/, $.comment, $._blank],

  word: ($) => $.identifier,

  supertypes: ($) => [
    $.expression,
    $.simple_statement,
    $.block_statement,
    $.type,
  ],

  inline: ($) => [
    $._name,
    $._body,
    $._statement_end,
    $._type_name,
    $._inside_simple,
  ],

  rules: {
    source_file: ($) =>
      repeat(
        choice(
          seq($.simple_statement, $._statement_end),
          $.block_statement,
          $.handler_definition,
          seq($.type_definition, $._statement_end),
          seq($.link_statement, $._statement_end),
        ),
      ),

    // ---- statements ----

    simple_statement: ($) =>
      choice(
        $.assignment,
        $.assert_statement,
        $.emit_statement,
        $.return_statement,
        $.break_statement,
        $.continue_statement,
        $.unlink_statement,
      ),

    block_statement: ($) => choice($.if_statement, $.loop_statement),

    _statement_end: ($) => choice($._newline, ","),

    handler_definition: ($) =>
      seq(
        field("name", $.class_name),
        optional(field("fields", $.handler_fields)),
        "=>",
        choice(
          field("body", $.block),
          seq(optional(","), field("body", $._on_one_line)),
        ),
      ),

    type_definition: ($) =>
      seq(
        "type",
        field("name", $.class_name),
        "=",
        optional($._break),
        field("type", $.type),
      ),

    link_statement: ($) =>
      seq(
        "link",
        field("path", $.string),
        optional(seq("as", field("alias", $._name))),
      ),

    // Inside a handler the path is any value, and what it opens has a name.
    _link_inside: ($) =>
      seq(
        "link",
        field("path", $.expression),
        "as",
        field("alias", $._name),
      ),

    _inside_simple: ($) =>
      choice($.simple_statement, alias($._link_inside, $.link_statement)),

    _inside: ($) =>
      choice(seq($._inside_simple, $._statement_end), $.block_statement),

    // A block on its header's line is one statement: no comma after it.
    _on_one_line: ($) =>
      choice(seq($._inside_simple, $._newline), $.block_statement),

    block: ($) => seq($._indent, repeat1($._inside), $._dedent),

    _body: ($) =>
      choice(
        field("body", $.block),
        seq(",", field("body", $._on_one_line)),
      ),

    if_statement: ($) =>
      seq("if", field("condition", $.expression), $._body),

    loop_statement: ($) =>
      seq(
        "loop",
        optional(
          seq(
            optional(seq(field("key", $.identifier), ",")),
            field("item", $.identifier),
            "over",
            field("container", $.expression),
          ),
        ),
        $._body,
      ),

    assignment: ($) =>
      seq(
        choice(
          seq(
            field("left", $._variable),
            optional(seq("∈", field("type", $.type))),
          ),
          field("left", alias($._part, $.member_expression)),
          field("left", alias($._part_at, $.index_expression)),
        ),
        field("operator", choice("=", "+=")),
        field("right", $.expression),
      ),

    // `type` is a word of the language only before a type's name.
    _variable: ($) => choice($.identifier, alias("type", $.identifier)),

    _place: ($) =>
      choice(
        $._variable,
        alias($._part, $.member_expression),
        alias($._part_at, $.index_expression),
      ),

    _part: ($) =>
      seq(field("object", $._place), ".", field("field", $._field_name)),

    _part_at: ($) =>
      seq(
        field("object", $._place),
        "[",
        optional($._break),
        field("index", $.expression),
        optional($._break),
        "]",
      ),

    assert_statement: ($) => seq("assert", $.expression),

    return_statement: ($) => seq("return", $.expression),

    break_statement: ($) => "break",

    continue_statement: ($) => "continue",

    unlink_statement: ($) => seq("unlink", $.expression),

    emit_statement: ($) =>
      seq(
        "emit",
        field("particle", $.expression),
        "to",
        field("target", choice($.core, $.this, $.base, $._name)),
        optional(
          seq("get", field("result", choice($.identifier, $.field_list))),
        ),
      ),

    core: (_) => "core",
    this: (_) => "this",
    base: (_) => "base",

    // The fields an `emit` reads out of its answer.
    field_list: ($) => seq("{", listed($, $.field), "}"),

    // The fields a handler takes; `…` at the end lets in others.
    handler_fields: ($) => seq("{", openly_listed($, $.field), "}"),

    field: ($) =>
      seq(
        field("name", $._field_name),
        optional(seq("∈", field("type", $.type))),
        optional(seq("as", field("alias", $.identifier))),
      ),

    // ---- expressions, one rule to a level, as in the parser ----

    expression: ($) => $._or,

    _or: ($) =>
      choice(alias($._or_binary, $.binary_expression), $._and),
    _or_binary: ($) => binary($._or, "or", $._and),

    _and: ($) =>
      choice(alias($._and_binary, $.binary_expression), $._not),
    _and_binary: ($) => binary($._and, "and", $._not),

    _not: ($) =>
      choice(alias($._not_unary, $.unary_expression), $._comparison),
    _not_unary: ($) => seq(field("operator", "not"), field("operand", $._not)),

    _comparison: ($) =>
      choice(alias($._compared, $.binary_expression), $._membership),
    _compared: ($) =>
      binary(
        $._membership,
        choice("=", "≠", "<", ">", "≤", "≥"),
        $._membership,
      ),

    _membership: ($) => choice($.type_test, $._sum),
    type_test: ($) =>
      seq(
        field("value", $._sum),
        choice(
          seq(field("operator", choice("∈", "∉")), field("type", $.type)),
          seq(
            field("operator", choice("is", alias($._is_not, "is not"))),
            field("class", $.class_name),
          ),
        ),
      ),

    _is_not: (_) => seq("is", "not"),

    _sum: ($) =>
      choice(alias($._sum_binary, $.binary_expression), $._product),
    _sum_binary: ($) => binary($._sum, choice("+", "-"), $._product),

    _product: ($) =>
      choice(alias($._product_binary, $.binary_expression), $._negated),
    _product_binary: ($) =>
      binary($._product, choice("*", "/"), $._negated),

    _negated: ($) =>
      choice(alias($._negative, $.unary_expression), $._postfix),
    _negative: ($) =>
      seq(field("operator", "-"), field("operand", $._negated)),

    _postfix: ($) =>
      choice(
        $.member_expression,
        $.index_expression,
        $.range_expression,
        $._primary,
      ),

    member_expression: ($) =>
      seq(field("object", $._postfix), ".", field("field", $._field_name)),

    index_expression: ($) =>
      seq(
        field("object", $._postfix),
        "[",
        optional($._break),
        field("index", $.expression),
        optional($._break),
        "]",
      ),

    // A round bracket leaves its end out: `xs(0, 3]`.
    range_expression: ($) =>
      seq(
        field("object", $._postfix),
        choice("[", "("),
        optional($._break),
        field("from", $.expression),
        optional($._break),
        ",",
        optional($._break),
        field("to", $.expression),
        optional($._break),
        choice("]", ")"),
      ),

    _primary: ($) =>
      choice(
        $.identifier,
        $.number,
        $.string,
        $.boolean,
        $.null,
        $.array,
        $.object,
        $.particle,
        $.parenthesized_expression,
      ),

    parenthesized_expression: ($) =>
      seq("(", optional($._break), $.expression, optional($._break), ")"),

    array: ($) => seq("[", listed($, $.expression), "]"),

    object: ($) => seq("{", listed($, $.pair), "}"),

    particle: ($) =>
      prec.right(
        seq(
          field("class", $.class_name),
          optional(field("fields", $.object)),
        ),
      ),

    pair: ($) =>
      seq(
        field("key", choice($._field_name, $.string)),
        optional(seq("∈", field("type", $.type))),
        "=",
        optional($._break),
        field("value", $.expression),
      ),

    // ---- types, which `∈` is followed by ----

    type: ($) =>
      choice(
        $.union_type,
        $._type_name,
        $.container_type,
        $.object_type,
        $.literal_type,
        $.parenthesized_type,
      ),

    _type_part: ($) =>
      choice(
        $._type_name,
        $.container_type,
        $.object_type,
        $.literal_type,
        $.parenthesized_type,
      ),

    union_type: ($) =>
      seq(
        $._type_part,
        repeat1(seq("∪", optional($._break), $._type_part)),
      ),

    _type_name: ($) =>
      choice(
        alias($.class_name, $.type_name),
        alias($.identifier, $.type_name),
        alias("null", $.type_name),
        alias($._container, $.type_name),
      ),

    // Read as class names are, or `Arrays` would be `Array` and an `s`.
    _container: (_) => choice(token(prec(1, "Array")), token(prec(1, "Object"))),

    // `Array of Number`
    container_type: ($) =>
      seq(alias($._container, $.type_name), "of", $._type_part),

    literal_type: ($) =>
      choice(
        alias($._plain_string, $.string),
        $.number,
        seq("-", $.number),
        $.boolean,
      ),

    parenthesized_type: ($) =>
      seq("(", optional($._break), $.type, optional($._break), ")"),

    object_type: ($) => seq("{", openly_listed($, $.field_type), "}"),

    more_fields: (_) => "…",

    field_type: ($) =>
      seq(
        field("name", choice($._field_name, alias($._plain_string, $.string))),
        // With no type it may hold anything.
        optional(seq("∈", field("type", $.type))),
      ),

    // ---- words and values ----

    _name: ($) => choice($.identifier, $.class_name),

    _field_name: ($) =>
      choice(
        alias($.identifier, $.field_name),
        alias($.class_name, $.field_name),
      ),

    // A name that starts with a capital is a particle's class.
    identifier: (_) => new RustRegex(`[[${LETTER}]--[A-Z]][${LETTER}\\p{N}]*`),

    class_name: (_) =>
      token(prec(1, new RustRegex(`[A-Z][${LETTER}\\p{N}]*`))),

    number: (_) => /[0-9]+(\.[0-9]*)?/,

    boolean: (_) => choice("true", "false"),

    null: (_) => "null",

    string: ($) =>
      seq(
        '"',
        repeat(choice($.string_content, $.escape_sequence, $.interpolation)),
        token.immediate('"'),
      ),

    _plain_string: ($) =>
      seq(
        '"',
        repeat(choice($.string_content, $.escape_sequence)),
        token.immediate('"'),
      ),

    escape_sequence: (_) =>
      token.immediate(/\\([ntr"\\$]|u\{[0-9a-fA-F]{1,6}\})/),

    // `$name`, `$name.field`
    interpolation: (_) =>
      token.immediate(new RustRegex(`\\$${NAME}(\\.${NAME})*`)),
  },
});

function binary(left, operator, right) {
  return seq(
    field("left", left),
    field("operator", operator),
    field("right", right),
  );
}
