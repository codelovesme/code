; Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
; The later of two patterns that match one word decides, in Neovim, Helix and
; Zed alike.

(identifier) @variable

(field_name) @property

(comment) @comment

(string) @string
(escape_sequence) @string.escape
(interpolation) @variable.special

(number) @number
(boolean) @boolean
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
  target: (identifier) @module)

(link_statement
  alias: (identifier) @module)
