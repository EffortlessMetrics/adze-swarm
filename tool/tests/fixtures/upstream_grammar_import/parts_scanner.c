#include "tree_sitter/parser.h"

void *tree_sitter_parts_external_scanner_create(void) { return 0; }
void tree_sitter_parts_external_scanner_destroy(void *payload) { (void)payload; }
unsigned tree_sitter_parts_external_scanner_serialize(void *payload, char *buffer) {
  (void)payload;
  (void)buffer;
  return 0;
}
void tree_sitter_parts_external_scanner_deserialize(void *payload, const char *buffer, unsigned length) {
  (void)payload;
  (void)buffer;
  (void)length;
}

// The rest of a comment that can hold others, or a parenthesis right behind a name.
bool tree_sitter_parts_external_scanner_scan(void *payload, TSLexer *lexer, const bool *valid) {
  (void)payload;
  if (valid[1] && lexer->lookahead == '(') {
    lexer->advance(lexer, false);
    lexer->result_symbol = 1;
    return true;
  }
  if (!valid[0]) return false;
  unsigned depth = 1;
  int32_t before = 0;
  while (depth > 0) {
    if (lexer->eof(lexer)) return false;
    int32_t c = lexer->lookahead;
    lexer->advance(lexer, false);
    if (before == '#' && c == '=') {
      depth++;
      c = 0;
    } else if (before == '=' && c == '#') {
      depth--;
      c = 0;
    }
    before = c;
  }
  lexer->result_symbol = 0;
  return true;
}
