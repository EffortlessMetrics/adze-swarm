#include "tree_sitter/parser.h"
#include <stdlib.h>

void *tree_sitter_marks_external_scanner_create(void) { return calloc(1, 1); }
void tree_sitter_marks_external_scanner_destroy(void *payload) { free(payload); }
unsigned tree_sitter_marks_external_scanner_serialize(void *payload, char *buffer) {
  buffer[0] = *(char *)payload;
  // Tree-sitter reads the state back before the next scan. XML relies on it.
  *(char *)payload = 0;
  return 1;
}
void tree_sitter_marks_external_scanner_deserialize(void *payload, const char *buffer, unsigned length) {
  *(char *)payload = length ? buffer[0] : 0;
}

bool tree_sitter_marks_external_scanner_scan(void *payload, TSLexer *lexer, const bool *valid) {
  char *given = payload;
  if (!valid[0] || *given == 2) return false;
  *given += 1;
  lexer->result_symbol = 0;
  return true;
}
