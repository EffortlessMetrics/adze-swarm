// Indentation scanner shared by the C and Rust backends. One test compiles it
// as C++, where `new` needs the C++ runtime library.
#include "tree_sitter/parser.h"
#include <stdlib.h>
#include <string.h>

enum { NEWLINE, INDENT, DEDENT };

typedef struct {
  uint8_t depth;
  uint8_t pending;
  uint8_t columns[64];
} Scanner;

#ifdef __cplusplus
extern "C" {
#endif

void *tree_sitter_indents_external_scanner_create(void) {
#ifdef __cplusplus
  return new Scanner;
#else
  return malloc(sizeof(Scanner));
#endif
}

void tree_sitter_indents_external_scanner_destroy(void *payload) {
#ifdef __cplusplus
  delete (Scanner *)payload;
#else
  free(payload);
#endif
}

unsigned tree_sitter_indents_external_scanner_serialize(void *payload, char *buffer) {
  Scanner *scanner = (Scanner *)payload;
  unsigned length = 2u + scanner->depth;
  memcpy(buffer, scanner, length);
  return length;
}

// The only place that initializes a new scanner.
void tree_sitter_indents_external_scanner_deserialize(void *payload, const char *buffer,
                                                      unsigned length) {
  Scanner *scanner = (Scanner *)payload;
  memset(scanner, 0, sizeof(Scanner));
  if (length > 0) memcpy(scanner, buffer, length);
}

bool tree_sitter_indents_external_scanner_scan(void *payload, TSLexer *lexer,
                                               const bool *valid) {
  Scanner *scanner = (Scanner *)payload;
  lexer->log(lexer, "scan at %u", lexer->get_column(lexer));
  // Tokens are zero bytes wide unless the end is marked again below.
  lexer->mark_end(lexer);
  if (valid[DEDENT] && scanner->pending > 0) {
    scanner->pending--;
    lexer->result_symbol = DEDENT;
    return true;
  }
  if (valid[NEWLINE]) {
    while (lexer->lookahead == ' ') lexer->advance(lexer, true);
    // An arrow ends a line too, which checks characters above one byte.
    if (lexer->lookahead == '\n' || lexer->lookahead == 0x2192) {
      lexer->advance(lexer, false);
      lexer->mark_end(lexer);
    } else if (!lexer->eof(lexer)) {
      return false;
    }
    lexer->result_symbol = NEWLINE;
    return true;
  }
  if (!valid[INDENT] && !valid[DEDENT]) return false;
  // Look past blank lines for the next column without consuming them.
  while (lexer->lookahead == ' ' || lexer->lookahead == '\n') lexer->advance(lexer, false);
  uint8_t column = lexer->eof(lexer) ? 0 : (uint8_t)lexer->get_column(lexer);
  uint8_t current = scanner->depth ? scanner->columns[scanner->depth - 1] : 0;
  if (valid[INDENT] && column > current && scanner->depth < sizeof(scanner->columns)) {
    scanner->columns[scanner->depth++] = column;
    lexer->result_symbol = INDENT;
    return true;
  }
  if (valid[DEDENT] && column < current) {
    while (scanner->depth && scanner->columns[scanner->depth - 1] > column) {
      scanner->depth--;
      scanner->pending++;
    }
    scanner->pending--;
    lexer->result_symbol = DEDENT;
    return true;
  }
  return false;
}

#ifdef __cplusplus
}
#endif
