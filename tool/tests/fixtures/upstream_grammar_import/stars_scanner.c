#include "tree_sitter/alloc.h"
#include "tree_sitter/parser.h"

void *tree_sitter_stars_external_scanner_create(void) { return ts_calloc(1, 1); }
void tree_sitter_stars_external_scanner_destroy(void *payload) { ts_free(payload); }
unsigned tree_sitter_stars_external_scanner_serialize(void *payload, char *buffer) {
  buffer[0] = *(char *)payload;
  return 1;
}
void tree_sitter_stars_external_scanner_deserialize(void *payload, const char *buffer, unsigned length) {
  *(char *)payload = length ? buffer[0] : 0;
}

// One star or tilde. In front of a space it can only close. Where it could do
// both, that depends on how many this reading had before.
bool tree_sitter_stars_external_scanner_scan(void *payload, TSLexer *lexer, const bool *valid) {
  char *odd = payload;
  int kind = lexer->lookahead == '*' ? 0 : lexer->lookahead == '~' ? 2 : -1;
  if (kind < 0) return false;
  lexer->advance(lexer, false);
  bool closes = valid[kind + 1];
  bool opens = valid[kind] && lexer->lookahead != ' ' && !lexer->eof(lexer);
  if (!closes && !opens) return false;
  lexer->result_symbol = kind + (closes && (!opens || *odd));
  *odd = !*odd;
  return true;
}
