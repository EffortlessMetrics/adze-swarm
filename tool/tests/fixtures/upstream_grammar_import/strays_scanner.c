#include "tree_sitter/parser.h"

void *tree_sitter_strays_external_scanner_create(void) { return 0; }
void tree_sitter_strays_external_scanner_destroy(void *payload) {}
unsigned tree_sitter_strays_external_scanner_serialize(void *payload, char *buffer) { return 0; }
void tree_sitter_strays_external_scanner_deserialize(void *payload, const char *buffer, unsigned length) {}

bool tree_sitter_strays_external_scanner_scan(void *payload, TSLexer *lexer, const bool *valid) {
  if (!valid[0]) return false;
  while (lexer->lookahead == ' ') lexer->advance(lexer, true);
  if (valid[1]) {
    while (!lexer->eof(lexer)) lexer->advance(lexer, false);
  } else if (lexer->lookahead == '\n') {
    lexer->advance(lexer, false);
  } else if (!lexer->eof(lexer)) {
    return false;
  }
  lexer->result_symbol = 0;
  return true;
}
