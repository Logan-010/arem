#include "tree_sitter/parser.h"
#include <wctype.h>

enum TokenType { BLOCK_COMMENT, DOCUMENTATION_COMMENT, LINE_TEST, FOREIGN_PURE };

void *tree_sitter_arem_external_scanner_create(void) { return NULL; }
void tree_sitter_arem_external_scanner_destroy(void *payload) { (void)payload; }
unsigned tree_sitter_arem_external_scanner_serialize(void *payload, char *buffer) {
  (void)payload;
  (void)buffer;
  return 0;
}
void tree_sitter_arem_external_scanner_deserialize(void *payload, const char *buffer, unsigned length) {
  (void)payload;
  (void)buffer;
  (void)length;
}

static bool take(TSLexer *lexer, int32_t ch) {
  if (lexer->lookahead != ch) return false;
  lexer->advance(lexer, false);
  return true;
}

static bool comment(TSLexer *lexer, bool *documentation) {
  if (!take(lexer, '(') || !take(lexer, '*')) return false;
  *documentation = false;
  if (take(lexer, '*')) {
    *documentation = lexer->lookahead != '*';
    // (**) is both the opening doc marker and the closing delimiter.
    if (take(lexer, ')')) return true;
  }

  unsigned depth = 1;
  while (!lexer->eof(lexer)) {
    if (take(lexer, '"')) {
      // Like the Arem lexer, ignore comment delimiters inside quoted strings.
      while (!lexer->eof(lexer) && !take(lexer, '"')) {
        if (take(lexer, '\\') && lexer->eof(lexer)) return false;
        lexer->advance(lexer, false);
      }
    } else if (take(lexer, '(')) {
      if (take(lexer, '*')) ++depth;
    } else if (take(lexer, '*')) {
      if (take(lexer, ')') && --depth == 0) return true;
    } else {
      lexer->advance(lexer, false);
    }
  }
  return false;
}

static bool identifier_start(int32_t ch) {
  return (ch >= 'a' && ch <= 'z') || (ch >= 'A' && ch <= 'Z') || ch == '_';
}

static bool identifier_continue(int32_t ch) {
  return identifier_start(ch) || (ch >= '0' && ch <= '9') || ch == '\'';
}

static bool word(TSLexer *lexer, const char *spelling) {
  for (const char *ch = spelling; *ch != '\0'; ++ch) {
    if (!take(lexer, *ch)) return false;
  }
  return !identifier_continue(lexer->lookahead);
}

static bool skip_header_trivia(TSLexer *lexer) {
  while (!lexer->eof(lexer)) {
    if (iswspace(lexer->lookahead)) {
      lexer->advance(lexer, false);
    } else if (lexer->lookahead == '(') {
      bool documentation;
      if (!comment(lexer, &documentation)) return false;
    } else if (take(lexer, '-')) {
      if (!take(lexer, '-')) return false;
      while (!lexer->eof(lexer) && lexer->lookahead != '\n' && lexer->lookahead != '\r') {
        lexer->advance(lexer, false);
      }
    } else {
      return true;
    }
  }
  return true;
}

bool tree_sitter_arem_external_scanner_scan(void *payload, TSLexer *lexer, const bool *valid_symbols) {
  (void)payload;
  bool line_start = lexer->get_column(lexer) == 0;
  while (iswspace(lexer->lookahead)) {
    if (lexer->lookahead == '\n') line_start = true;
    lexer->advance(lexer, true);
  }

  if (lexer->lookahead == '(' && (valid_symbols[BLOCK_COMMENT] || valid_symbols[DOCUMENTATION_COMMENT])) {
    bool documentation;
    if (!comment(lexer, &documentation)) return false;
    lexer->result_symbol = documentation ? DOCUMENTATION_COMMENT : BLOCK_COMMENT;
    return valid_symbols[lexer->result_symbol];
  }

  // `pure` can be an argument, including at the end of a module binding.
  if (valid_symbols[FOREIGN_PURE] && lexer->lookahead == 'p') {
    if (!word(lexer, "pure")) return false;
    lexer->mark_end(lexer);
    if (!skip_header_trivia(lexer) || !word(lexer, "foreign")) return false;
    lexer->result_symbol = FOREIGN_PURE;
    return true;
  }

  // `test` remains a regular identifier unless a declaration header starts
  // on a new line. The grammar handles inline headers after `;;`.
  if (!valid_symbols[LINE_TEST] || !line_start || !word(lexer, "test")) return false;
  lexer->mark_end(lexer);
  if (!skip_header_trivia(lexer) || !identifier_start(lexer->lookahead)) return false;
  do {
    lexer->advance(lexer, false);
  } while (identifier_continue(lexer->lookahead));
  if (!skip_header_trivia(lexer) || lexer->lookahead != '=') return false;
  lexer->result_symbol = LINE_TEST;
  return true;
}
