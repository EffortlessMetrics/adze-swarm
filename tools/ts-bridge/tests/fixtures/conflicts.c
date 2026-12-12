// A small ABI-15 grammar with one external terminal, one alias without a
// parse-table column, and a conflict wider than the old 32-action buffer.
#include <tree_sitter/parser.h>

#define SHIFT_X { .action = { .shift = { .type = TSParseActionTypeShift, .state = 2 } } }
#define FOUR_SHIFTS SHIFT_X, SHIFT_X, SHIFT_X, SHIFT_X
static const TSParseActionEntry actions[] = {
    { .entry = {0, false} },
    { .entry = {35, false} },
    FOUR_SHIFTS, FOUR_SHIFTS, FOUR_SHIFTS, FOUR_SHIFTS,
    FOUR_SHIFTS, FOUR_SHIFTS, FOUR_SHIFTS, FOUR_SHIFTS,
    SHIFT_X, SHIFT_X, SHIFT_X,
    { .entry = {1, true} },
    { .action = { .type = TSParseActionTypeAccept } },
};
static const uint16_t table[3][4] = {
    [1] = { [2] = 1, [3] = 2 },
    [2] = { [0] = 37 },
};
static const char *const names[] = {"end", "x", "external", "root", "alias"};
static const TSSymbolMetadata metadata[5] = {0};
static const TSLanguage language = {
    .version = 15,
    .symbol_count = 4,
    .alias_count = 1,
    .token_count = 3,
    .external_token_count = 1,
    .state_count = 3,
    .large_state_count = 3,
    .parse_table = &table[0][0],
    .parse_actions = actions,
    .symbol_names = names,
    .symbol_metadata = metadata,
};

const TSLanguage *tree_sitter_conflicts(void) { return &language; }

const TSLanguage *tree_sitter_no_start(void) {
    // Only the recovery row reaches Accept. Scanning all rows would
    // misidentify the root even though the initial row cannot reach it.
    static const uint16_t recovery_only[3][4] = {
        [0] = { [3] = 2 },
        [1] = { [2] = 1 },
        [2] = { [0] = 37 },
    };
    static TSLanguage no_start;
    no_start = language;
    no_start.parse_table = &recovery_only[0][0];
    return &no_start;
}

const TSLanguage *tree_sitter_future(void) {
    static const TSLanguage future = { .version = 23 };
    return &future;
}

const TSLanguage *tree_sitter_oversize(void) {
    static const TSLanguage large = { .version = 15, .state_count = 65537, .symbol_count = 5 };
    return &large;
}
