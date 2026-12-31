#include "tree_sitter/parser.h"

void *tree_sitter_again_external_scanner_create(void) { return 0; }
void tree_sitter_again_external_scanner_destroy(void *payload) {}
unsigned tree_sitter_again_external_scanner_serialize(void *payload, char *buffer) { return 0; }
void tree_sitter_again_external_scanner_deserialize(void *payload, const char *buffer, unsigned length) {}

bool tree_sitter_again_external_scanner_scan(void *payload, TSLexer *lexer, const bool *valid) {
  if (!valid[0] || valid[1]) return false;
  while (lexer->lookahead == ' ') lexer->advance(lexer, true);
  if (lexer->lookahead != '-') return false;
  lexer->result_symbol = 0;
  return true;
}
