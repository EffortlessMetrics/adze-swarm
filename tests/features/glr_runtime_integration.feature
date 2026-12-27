# Runs as a test: runtime/tests/feature_scenarios.rs
#
# That file defines the grammars and the wording of every step. @glr needs the
# `glr` feature, and @no-glr describes a build without it. A fully parenthesized
# tree shows how the operators grouped.

Feature: Generated parser behavior
  As an Adze user
  I want my declared precedence and associativity to decide the tree
  So that expressions parse the way my grammar says

  # Left associativity

  Scenario: Left-associative multiplication
    Given the arithmetic grammar
    When I parse "1 * 2 * 3"
    Then the tree is ((1 * 2) * 3)

  Scenario: Left-associative addition
    Given the addition grammar
    When I parse "5 + 10 + 15"
    Then the tree is ((5 + 10) + 15)

  Scenario: Chain of left-associative operations
    Given the arithmetic grammar
    When I parse "100 - 20 - 10 - 5"
    Then the tree is (((100 - 20) - 10) - 5)
    And the value is 65

  # Right associativity

  Scenario: Right-associative exponentiation
    Given the power grammar
    When I parse "2^3^4"
    Then the tree is (2 ^ (3 ^ 4))

  Scenario: Right-associative assignment
    Given the operator levels grammar
    When I parse "a = b = c = 5"
    Then the tree is (a = (b = (c = 5)))

  # Mixed precedence

  Scenario: Addition and multiplication with correct precedence
    Given the operator levels grammar
    When I parse "1 + 2 * 3"
    Then the tree is (1 + (2 * 3))
    And the value is 7

  Scenario: Three levels of precedence
    Given the operator levels grammar
    When I parse "a or b and c == d"
    Then the tree is (a or (b and (c == d)))

  Scenario: Parentheses override precedence
    Given the operator levels grammar
    When I parse "(1 + 2) * 3"
    Then the tree is ((1 + 2) * 3)
    And the value is 9

  Scenario: High precedence levels
    Given the operator levels grammar
    When I parse "2 * 3 ^ 4 * 5"
    Then the tree is ((2 * (3 ^ 4)) * 5)

  # Conflicts and engine selection

  Scenario: Precedence settles a conflict before parsing
    Given the operator levels grammar
    When I parse "1 + 2 * 3"
    Then the parse table has no conflicts
    And the deterministic LR engine is selected
    And the parse is complete with no diagnostics
    And 0 complete readings are recorded

  Scenario: A grammar without precedence keeps its conflicts
    Given the ambiguous grammar
    Then the parse table has conflicts

  @glr
  Scenario: Ambiguous grammar with multiple valid parses
    Given the ambiguous grammar
    When I parse "1 + 2 * 3"
    Then the streaming GLR engine is selected
    And 2 complete readings are recorded
    And the tree is ((1 + 2) * 3) or else (1 + (2 * 3))

  @no-glr
  Scenario: A conflicted grammar without GLR uses the LR parser
    Given the ambiguous grammar
    When I parse "1 + 2 * 3"
    Then the deterministic LR engine is selected
    And 0 complete readings are recorded
    And the tree is ((1 + 2) * 3) or else (1 + (2 * 3))

  # Errors

  Scenario: Empty input
    Given the arithmetic grammar
    When I parse ""
    Then parsing fails at bytes 0..0

  Scenario: Empty input for a conflicted grammar
    Given the ambiguous grammar
    When I parse ""
    Then parsing fails at bytes 0..0

  # Regressions

  # A module may hold no statements, so state 0 must accept the end of input as
  # well as the first token of a statement.
  Scenario: Python module with no statements
    Given the Python grammar
    When I parse ""
    Then state 0 can both shift and reduce
    And the parse is complete with no diagnostics

  @glr
  Scenario: Python file starting with a function definition
    Given the Python grammar
    When I parse "def f():\n    pass\n"
    Then the streaming GLR engine is selected
    And the parse is complete with no diagnostics
