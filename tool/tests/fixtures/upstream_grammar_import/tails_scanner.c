#include "tree_sitter/parser.h"

void *tree_sitter_tails_external_scanner_create(void) { return 0; }
void tree_sitter_tails_external_scanner_destroy(void *payload) {}
unsigned tree_sitter_tails_external_scanner_serialize(void *payload, char *buffer) { return 0; }
void tree_sitter_tails_external_scanner_deserialize(void *payload, const char *buffer, unsigned length) {}

bool tree_sitter_tails_external_scanner_scan(void *payload, TSLexer *lexer, const bool *valid) {
  if (valid[1]) {
    while (!lexer->eof(lexer)) lexer->advance(lexer, false);
    lexer->result_symbol = 1;
    return true;
  }
  while (lexer->lookahead == ' ' || lexer->lookahead == '\n') lexer->advance(lexer, true);
  if (!valid[0] || lexer->lookahead != '=') return false;
  while (!lexer->eof(lexer) && lexer->lookahead != '\n') lexer->advance(lexer, false);
  lexer->result_symbol = 0;
  return true;
}
