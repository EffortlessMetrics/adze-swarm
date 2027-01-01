#include "tree_sitter/parser.h"
#include <stdlib.h>
#include <string.h>

enum { NEWLINE, INDENT, DEDENT, CLOSE };
typedef struct {
  unsigned char depth;
  unsigned char widths[31];
} Blocks;

void *tree_sitter_blocks_external_scanner_create(void) { return calloc(1, sizeof(Blocks)); }
void tree_sitter_blocks_external_scanner_destroy(void *payload) { free(payload); }
unsigned tree_sitter_blocks_external_scanner_serialize(void *payload, char *buffer) {
  memcpy(buffer, payload, sizeof(Blocks));
  return sizeof(Blocks);
}
void tree_sitter_blocks_external_scanner_deserialize(void *payload, const char *buffer, unsigned length) {
  memset(payload, 0, sizeof(Blocks));
  if (length == sizeof(Blocks)) memcpy(payload, buffer, length);
}

bool tree_sitter_blocks_external_scanner_scan(void *payload, TSLexer *lexer, const bool *valid) {
  Blocks *blocks = payload;
  bool line_end = false;
  int width = 0;
  lexer->mark_end(lexer);
  for (;; lexer->advance(lexer, true)) {
    if (lexer->lookahead == '\n') {
      line_end = true;
      width = 0;
    } else if (lexer->lookahead == ' ') {
      width += 1;
    } else if (lexer->eof(lexer)) {
      line_end = true;
      width = 0;
      break;
    } else {
      break;
    }
  }
  if (!line_end) return false;
  if (width > 255) width = 255;
  int top = blocks->widths[blocks->depth];
  if (valid[INDENT] && width > top && blocks->depth < 30) {
    blocks->widths[++blocks->depth] = (unsigned char)width;
    lexer->result_symbol = INDENT;
    return true;
  }
  if ((valid[DEDENT] || (!valid[NEWLINE] && !valid[CLOSE])) && width < top) {
    blocks->depth -= 1;
    lexer->result_symbol = DEDENT;
    return true;
  }
  if (valid[NEWLINE]) {
    lexer->result_symbol = NEWLINE;
    return true;
  }
  return false;
}
