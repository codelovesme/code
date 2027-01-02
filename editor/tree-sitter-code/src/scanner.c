// Where a line ends, and what that means: the end of a statement, the start or
// the end of a body, the next item of a list, or nothing at all. The rules are
// `tokenize`'s in the language's `src/lexer.rs`.
//
// Texts and comments are read here too, so that a `|` within a text is not
// taken for a comment.

#include "tree_sitter/array.h"
#include "tree_sitter/parser.h"

enum Token {
    NEWLINE,
    INDENT,
    DEDENT,
    BREAK,
    COMMENT,
    BLANK,
    STRING_CONTENT,
    // In no rule. That it is asked for says the parser is past an error, and
    // asks for everything.
    RECOVERING,
    // The brackets, in the order of `BRACKETS`.
    BRACKET,
};

static const char BRACKETS[] = "()[]{}";

typedef struct {
    // How far in each open body is.
    Array(uint16_t) indents;
    // How far in the line is that the last statement's end, or the last body's
    // start, was followed by.
    uint16_t next;
    // The brackets that are open, outermost first.
    Array(char) brackets;
    // Whether the comment read last had its line to itself, so that the end of
    // that line means nothing.
    bool comment_alone;
} Scanner;

static void skip(TSLexer *lexer) { lexer->advance(lexer, true); }
static void advance(TSLexer *lexer) { lexer->advance(lexer, false); }

static bool is_space(int32_t c) {
    return c == ' ' || c == '\t' || c == '\r' || c == '\f' || c == '\v';
}

static bool found(TSLexer *lexer, enum Token token) {
    lexer->result_symbol = token;
    return true;
}

// From the start of a line, how far in the next one is that has more than a
// comment on it. -1 when a tab stands in that line's indentation.
static int next_indent(TSLexer *lexer) {
    for (;;) {
        int width = 0;
        bool tab = false;
        while (is_space(lexer->lookahead)) {
            tab |= lexer->lookahead == '\t';
            width++;
            advance(lexer);
        }
        if (lexer->lookahead == '|') {
            while (lexer->lookahead != '\n' && !lexer->eof(lexer)) advance(lexer);
        }
        if (lexer->eof(lexer)) return 0;
        if (lexer->lookahead != '\n') return tab ? -1 : width;
        advance(lexer);
    }
}

// Whether a line that far in goes on with a body that is open. One further in
// than the statement before it, or between two bodies, belongs to neither.
static bool is_open(const Scanner *scanner, int indent) {
    if (indent == 0) return true;
    for (uint32_t i = 0; i < scanner->indents.size; i++) {
        if (*array_get(&scanner->indents, i) == indent) return true;
    }
    return false;
}

void *tree_sitter_code_external_scanner_create(void) {
    Scanner *scanner = ts_calloc(1, sizeof(Scanner));
    array_init(&scanner->indents);
    array_init(&scanner->brackets);
    return scanner;
}

void tree_sitter_code_external_scanner_destroy(void *payload) {
    Scanner *scanner = payload;
    array_delete(&scanner->indents);
    array_delete(&scanner->brackets);
    ts_free(scanner);
}

unsigned tree_sitter_code_external_scanner_serialize(void *payload, char *buffer) {
    Scanner *scanner = payload;
    unsigned size = 0;
    buffer[size++] = (char)scanner->comment_alone;
    buffer[size++] = (char)(scanner->next & 0xff);
    buffer[size++] = (char)(scanner->next >> 8);
    // The innermost ones, where there are too many: they are met first.
    uint32_t open = scanner->brackets.size, kept = open < 255 ? open : 255;
    buffer[size++] = (char)kept;
    for (uint32_t i = open - kept; i < open; i++) {
        buffer[size++] = *array_get(&scanner->brackets, i);
    }
    for (uint32_t i = 0; i < scanner->indents.size; i++) {
        if (size + 2 > TREE_SITTER_SERIALIZATION_BUFFER_SIZE) break;
        uint16_t indent = *array_get(&scanner->indents, i);
        buffer[size++] = (char)(indent & 0xff);
        buffer[size++] = (char)(indent >> 8);
    }
    return size;
}

static uint16_t read_width(const char *buffer) {
    return (uint16_t)((uint8_t)buffer[0] | (uint8_t)buffer[1] << 8);
}

void tree_sitter_code_external_scanner_deserialize(void *payload, const char *buffer,
                                                   unsigned length) {
    Scanner *scanner = payload;
    scanner->comment_alone = length > 0 && buffer[0];
    scanner->next = length > 2 ? read_width(buffer + 1) : 0;
    array_clear(&scanner->indents);
    array_clear(&scanner->brackets);
    unsigned kept = length > 3 ? (uint8_t)buffer[3] : 0;
    for (unsigned at = 4; at < 4 + kept; at++) array_push(&scanner->brackets, buffer[at]);
    for (unsigned at = 4 + kept; at + 1 < length; at += 2) {
        array_push(&scanner->indents, read_width(buffer + at));
    }
}

bool tree_sitter_code_external_scanner_scan(void *payload, TSLexer *lexer,
                                            const bool *valid) {
    Scanner *scanner = payload;
    bool recovering = valid[RECOVERING];

    if (valid[STRING_CONTENT] && !recovering) {
        bool any = false;
        while (!lexer->eof(lexer) && lexer->lookahead != '"' && lexer->lookahead != '\\' &&
               lexer->lookahead != '$') {
            advance(lexer);
            any = true;
        }
        return any && found(lexer, STRING_CONTENT);
    }

    int open = scanner->indents.size ? *array_back(&scanner->indents) : 0;
    if (valid[DEDENT] && scanner->next < open) {
        (void)array_pop(&scanner->indents);
        return found(lexer, DEDENT);
    }

    // Every token that ends a line takes the line's end with it.
    bool line_start = lexer->get_column(lexer) == 0;
    while (is_space(lexer->lookahead)) skip(lexer);

    if (lexer->lookahead == '|') {
        while (lexer->lookahead != '\n' && !lexer->eof(lexer)) advance(lexer);
        scanner->comment_alone = line_start;
        return found(lexer, COMMENT);
    }

    if (lexer->eof(lexer)) {
        scanner->next = 0;
        return valid[NEWLINE] && !recovering && found(lexer, NEWLINE);
    }
    for (int i = 0; BRACKETS[i]; i++) {
        if (lexer->lookahead != BRACKETS[i]) continue;
        if (!valid[BRACKET + i]) return false;
        advance(lexer);
        if (i % 2 == 0) {
            array_push(&scanner->brackets, BRACKETS[i]);
        } else if (scanner->brackets.size) {
            // Any closer closes: a range ends as it likes, `xs[0, 3)`.
            (void)array_pop(&scanner->brackets);
        }
        lexer->mark_end(lexer);
        return found(lexer, BRACKET + i);
    }
    if (lexer->lookahead != '\n') return false;

    bool alone = line_start || scanner->comment_alone;
    scanner->comment_alone = false;
    advance(lexer);
    lexer->mark_end(lexer);
    // One that is never closed would take the rest of the file with it.
    if (recovering) array_clear(&scanner->brackets);
    bool round = scanner->brackets.size && *array_back(&scanner->brackets) == '(';
    if (alone || round) return found(lexer, BLANK);
    if (valid[BREAK] && !recovering) return found(lexer, BREAK);

    int indent = next_indent(lexer);
    if (valid[INDENT] && indent > open) {
        array_push(&scanner->indents, (uint16_t)indent);
        scanner->next = (uint16_t)indent;
        return found(lexer, INDENT);
    }
    if (valid[NEWLINE] && is_open(scanner, indent)) {
        scanner->next = (uint16_t)indent;
        return found(lexer, NEWLINE);
    }
    if (!recovering) return false;
    // Not a token any rule has, so that what is wrong stays wrong.
    scanner->next = (uint16_t)(indent < 0 || indent > open ? open : indent);
    return found(lexer, RECOVERING);
}
