#include "tree_sitter/parser.h"

void *tree_sitter_breaks_external_scanner_create(void) { return 0; }
void tree_sitter_breaks_external_scanner_destroy(void *payload) { (void)payload; }
unsigned tree_sitter_breaks_external_scanner_serialize(void *payload, char *buffer) {
  (void)payload;
  (void)buffer;
  return 0;
}
void tree_sitter_breaks_external_scanner_deserialize(void *payload, const char *buffer, unsigned length) {
  (void)payload;
  (void)buffer;
  (void)length;
}

// A mark is `@`, and text is made of digits.
bool tree_sitter_breaks_external_scanner_scan(void *payload, TSLexer *lexer, const bool *valid) {
  (void)payload;
  if (!valid[1]) return false;
  while (lexer->lookahead == ' ') lexer->advance(lexer, true);
  if (lexer->lookahead == '@' && valid[0]) {
    lexer->advance(lexer, false);
    lexer->result_symbol = 0;
    return true;
  }
  if (lexer->lookahead < '0' || lexer->lookahead > '9') return false;
  while (lexer->lookahead >= '0' && lexer->lookahead <= '9') lexer->advance(lexer, false);
  lexer->result_symbol = 1;
  return true;
}
