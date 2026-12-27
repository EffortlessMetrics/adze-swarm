#include "tree_sitter/parser.h"

void *tree_sitter_scanned_external_scanner_create(void) { return 0; }
void tree_sitter_scanned_external_scanner_destroy(void *payload) { (void)payload; }
unsigned tree_sitter_scanned_external_scanner_serialize(void *payload, char *buffer) {
  (void)payload;
  (void)buffer;
  return 0;
}
void tree_sitter_scanned_external_scanner_deserialize(void *payload, const char *buffer, unsigned length) {
  (void)payload;
  (void)buffer;
  (void)length;
}

// Text starts at a capital letter and ends before `>`.
bool tree_sitter_scanned_external_scanner_scan(void *payload, TSLexer *lexer, const bool *valid) {
  (void)payload;
  if (!valid[0]) return false;
  while (lexer->lookahead == ' ' || lexer->lookahead == '\n') lexer->advance(lexer, true);
  if (lexer->lookahead < 'A' || lexer->lookahead > 'Z') return false;
  while (lexer->lookahead && lexer->lookahead != '>') lexer->advance(lexer, false);
  lexer->result_symbol = 0;
  return true;
}
