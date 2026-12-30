#include "tree_sitter/parser.h"

void *tree_sitter_lines_external_scanner_create(void) { return 0; }
void tree_sitter_lines_external_scanner_destroy(void *payload) { (void)payload; }
unsigned tree_sitter_lines_external_scanner_serialize(void *payload, char *buffer) {
  (void)payload;
  (void)buffer;
  return 0;
}
void tree_sitter_lines_external_scanner_deserialize(void *payload, const char *buffer, unsigned length) {
  (void)payload;
  (void)buffer;
  (void)length;
}

// The colon before a quote.
bool tree_sitter_lines_external_scanner_scan(void *payload, TSLexer *lexer, const bool *valid) {
  (void)payload;
  if (!valid[0]) return false;
  while (lexer->lookahead == ' ') lexer->advance(lexer, true);
  if (lexer->lookahead != ':') return false;
  lexer->advance(lexer, false);
  lexer->mark_end(lexer);
  lexer->result_symbol = 0;
  return lexer->lookahead == '"';
}
