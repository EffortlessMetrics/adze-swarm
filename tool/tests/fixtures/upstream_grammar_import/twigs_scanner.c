#include "tree_sitter/parser.h"

void *tree_sitter_twigs_external_scanner_create(void) { return 0; }
void tree_sitter_twigs_external_scanner_destroy(void *payload) {}
unsigned tree_sitter_twigs_external_scanner_serialize(void *payload, char *buffer) { return 0; }
void tree_sitter_twigs_external_scanner_deserialize(void *payload, const char *buffer, unsigned length) {}

enum { REMARK, OPEN };

bool tree_sitter_twigs_external_scanner_scan(void *payload, TSLexer *lexer, const bool *valid) {
  while (lexer->lookahead == ' ') lexer->advance(lexer, true);
  int32_t first = lexer->lookahead;
  if (first == '%' && valid[REMARK]) {
    do lexer->advance(lexer, false);
    while (lexer->lookahead != '%' && !lexer->eof(lexer));
    if (lexer->eof(lexer)) return false;
    lexer->result_symbol = REMARK;
  } else if (first == '(' && valid[OPEN]) {
    lexer->result_symbol = OPEN;
  } else {
    return false;
  }
  lexer->advance(lexer, false);
  return true;
}
