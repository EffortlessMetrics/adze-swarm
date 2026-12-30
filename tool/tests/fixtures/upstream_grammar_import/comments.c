#include "tree_sitter/parser.h"
#include <stdlib.h>
#include <string.h>

enum { INSIDE, OPEN, BODY, CLOSE, JOIN, TURN };

// The number of `=` in the opening bracket that is still open, plus one. The
// second byte tells whether quotes stay apart.
void *tree_sitter_comments_external_scanner_create(void) { return calloc(2, 1); }
void tree_sitter_comments_external_scanner_destroy(void *payload) { free(payload); }
unsigned tree_sitter_comments_external_scanner_serialize(void *payload, char *buffer) {
  memcpy(buffer, payload, 2);
  return 2;
}
void tree_sitter_comments_external_scanner_deserialize(void *payload, const char *buffer, unsigned length) {
  memset(payload, 0, 2);
  if (length == 2) memcpy(payload, buffer, 2);
}

// `[`, any number of `=`, `[`. The end is the same with `]`.
static char bracket(TSLexer *lexer, char side) {
  char level = 1;
  if (lexer->lookahead != side) return 0;
  lexer->advance(lexer, false);
  for (; lexer->lookahead == '='; level++) lexer->advance(lexer, false);
  if (lexer->lookahead != side) return 0;
  lexer->advance(lexer, false);
  return level;
}

bool tree_sitter_comments_external_scanner_scan(void *payload, TSLexer *lexer, const bool *valid) {
  char *level = payload;
  if (valid[TURN] && !valid[BODY]) {
    if (lexer->lookahead != '+' && lexer->lookahead != '-') return false;
    level[1] = lexer->lookahead == '-';
    lexer->advance(lexer, false);
    lexer->result_symbol = TURN;
    return true;
  }
  if (valid[JOIN] && !valid[BODY] && !level[1] && lexer->lookahead == '"') {
    lexer->result_symbol = JOIN;
    return true;
  }
  if (*level && (valid[BODY] || valid[CLOSE])) {
    bool any = false;
    for (; lexer->lookahead; any = true) {
      lexer->mark_end(lexer);
      if (lexer->lookahead != ']') {
        lexer->advance(lexer, false);
        continue;
      }
      if (bracket(lexer, ']') != *level) continue;
      lexer->result_symbol = any ? BODY : CLOSE;
      if (!any) {
        lexer->mark_end(lexer);
        *level = 0;
      }
      return true;
    }
    return false;
  }
  if (valid[INSIDE]) {
    bool any = false;
    for (; lexer->lookahead; any = true) {
      lexer->mark_end(lexer);
      if (lexer->lookahead == '*') {
        lexer->advance(lexer, false);
        if (lexer->lookahead == '/') break;
      } else {
        lexer->advance(lexer, false);
      }
    }
    lexer->result_symbol = INSIDE;
    return any && lexer->lookahead;
  }
  if (!valid[OPEN]) return false;
  while (lexer->lookahead == ' ' || lexer->lookahead == '\n') lexer->advance(lexer, true);
  *level = bracket(lexer, '[');
  lexer->result_symbol = OPEN;
  return *level != 0;
}
