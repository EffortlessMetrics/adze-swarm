#include "tree_sitter/parser.h"

enum { LINE_END, SIGN, RAW, BLOCK, MARK };

void *tree_sitter_readings_external_scanner_create(void) { return 0; }
void tree_sitter_readings_external_scanner_destroy(void *payload) { (void)payload; }
unsigned tree_sitter_readings_external_scanner_serialize(void *payload, char *buffer) {
  (void)payload;
  (void)buffer;
  return 0;
}
void tree_sitter_readings_external_scanner_deserialize(void *payload, const char *buffer, unsigned length) {
  (void)payload;
  (void)buffer;
  (void)length;
}

bool tree_sitter_readings_external_scanner_scan(void *payload, TSLexer *lexer, const bool *valid) {
  (void)payload;
  if (valid[MARK]) {
    lexer->result_symbol = MARK;
    return true;
  }
  bool space = false;
  while (lexer->lookahead == ' ') {
    lexer->advance(lexer, true);
    space = true;
  }
  if (valid[LINE_END] && lexer->lookahead == '\n') {
    lexer->advance(lexer, false);
    lexer->result_symbol = LINE_END;
    return true;
  }
  // `a -b` applies `a`, but `a - b` and `a-b` subtract.
  if (valid[SIGN] && space && lexer->lookahead == '-') {
    lexer->advance(lexer, false);
    lexer->result_symbol = SIGN;
    return lexer->lookahead != ' ';
  }
  bool any = false;
  if (valid[BLOCK] && lexer->lookahead == '/') {
    lexer->advance(lexer, false);
    any = true;
    if (lexer->lookahead == '*') {
      lexer->advance(lexer, false);
      int before = 0;
      while (lexer->lookahead && (before != '*' || lexer->lookahead != '/')) {
        before = lexer->lookahead;
        lexer->advance(lexer, false);
      }
      if (!lexer->lookahead) return false;
      lexer->advance(lexer, false);
      lexer->result_symbol = BLOCK;
      return true;
    }
  }
  if (!valid[RAW]) return false;
  while (lexer->lookahead && lexer->lookahead != ';' && lexer->lookahead != '\n') {
    lexer->advance(lexer, false);
    any = true;
  }
  lexer->result_symbol = RAW;
  return any;
}
