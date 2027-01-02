; Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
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
  (pass_statement)
  "send"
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
  "new"
  "use"
  "for"
  "unlink"
  "as"
  "type"
  "of"
] @keyword

[
  "and"
  "or"
  "not"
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

(failure_handler
  name: (class_name) @function)

(send_statement
  particle: (particle
    class: (class_name) @function))

(emit_statement
  particle: (particle
    class: (class_name) @function))

(send_statement
  target: (identifier) @namespace)

(emit_statement
  target: (identifier) @namespace)

(link_statement
  alias: (identifier) @namespace)

(use_clause
  mine: (identifier) @namespace
  its: (identifier) @namespace)
