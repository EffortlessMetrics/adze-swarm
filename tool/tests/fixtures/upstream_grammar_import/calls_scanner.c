#include "tree_sitter/parser.h"

void *tree_sitter_calls_external_scanner_create(void) { return 0; }
void tree_sitter_calls_external_scanner_destroy(void *payload) { (void)payload; }
unsigned tree_sitter_calls_external_scanner_serialize(void *payload, char *buffer) {
  (void)payload;
  (void)buffer;
  return 0;
}
void tree_sitter_calls_external_scanner_deserialize(void *payload, const char *buffer, unsigned length) {
  (void)payload;
  (void)buffer;
  (void)length;
}

// Two dots, or a text. Where two dots can come, one dot is a text of its own.
bool tree_sitter_calls_external_scanner_scan(void *payload, TSLexer *lexer, const bool *valid) {
  (void)payload;
  if (!valid[1]) return false;
  while (lexer->lookahead == ' ') lexer->advance(lexer, true);
  if (valid[0] && lexer->lookahead == '.') {
    lexer->advance(lexer, false);
    lexer->result_symbol = 1;
    if (lexer->lookahead == '.') {
      lexer->advance(lexer, false);
      lexer->result_symbol = 0;
    }
    return true;
  }
  bool any = false;
  while (lexer->lookahead == '.' || (lexer->lookahead >= 'a' && lexer->lookahead <= 'z')) {
    lexer->advance(lexer, false);
    any = true;
  }
  lexer->result_symbol = 1;
  return any;
}
