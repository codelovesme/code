; Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
; `../tree-sitter-code/queries/highlights.scm` with the names Helix has for the
; same things. Of two patterns that match one word, the later decides.

(identifier) @variable

(field_name) @variable.other.member

(comment) @comment

(string) @string
(escape_sequence) @constant.character.escape
(interpolation) @variable.other.member

(number) @constant.numeric
(boolean) @constant.builtin.boolean
(null) @constant.builtin

[
  (core)
  (this)
  (base)
] @variable.builtin

[
  "assert"
  (break_statement)
  (continue_statement)
  "emit"
  "get"
  "if"
  "loop"
  "over"
  "return"
  "to"
] @keyword

[
  "link"
  "unlink"
  "as"
  "type"
  "of"
] @keyword

[
  "and"
  "or"
  "not"
  "is"
] @keyword.operator

[
  "="
  "+="
  "≠"
  "<"
  ">"
  "≤"
  "≥"
  "+"
  "-"
  "*"
  "/"
  "=>"
  "∈"
  "∉"
  "∪"
] @operator

(more_fields) @operator

[
  "{"
  "}"
  "["
  "]"
  "("
  ")"
] @punctuation.bracket

[
  ","
  "."
] @punctuation.delimiter

(type_name) @type
(class_name) @type

(handler_definition
  name: (class_name) @function)

(emit_statement
  particle: (particle
    class: (class_name) @function))

(emit_statement
  target: (identifier) @namespace)

(link_statement
  alias: (identifier) @namespace)
