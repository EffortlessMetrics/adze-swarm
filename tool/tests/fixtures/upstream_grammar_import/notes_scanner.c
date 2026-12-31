#include "tree_sitter/parser.h"

void *tree_sitter_notes_external_scanner_create(void) { return 0; }
void tree_sitter_notes_external_scanner_destroy(void *payload) { (void)payload; }
unsigned tree_sitter_notes_external_scanner_serialize(void *payload, char *buffer) {
  (void)payload;
  (void)buffer;
  return 0;
}
void tree_sitter_notes_external_scanner_deserialize(void *payload, const char *buffer, unsigned length) {
  (void)payload;
  (void)buffer;
  (void)length;
}

// Text between two `~`.
bool tree_sitter_notes_external_scanner_scan(void *payload, TSLexer *lexer, const bool *valid) {
  (void)payload;
  if (!valid[0] || lexer->lookahead != '~') return false;
  do {
    lexer->advance(lexer, false);
    if (lexer->eof(lexer)) return false;
  } while (lexer->lookahead != '~');
  lexer->advance(lexer, false);
  lexer->result_symbol = 0;
  return true;
}
