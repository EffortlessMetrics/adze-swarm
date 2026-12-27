"""A calculator with a recursive descent parser."""
import operator, re

TOKEN = re.compile(r'''
    \s* (?: (?P<number> \d+ (?:\.\d*)? )
          | (?P<name>   [a-z_]\w* )
          | (?P<op>     \*\* | [-+*/()=] ) )
''', re.VERBOSE | re.IGNORECASE)

OPERATORS = {
    '+': (1, operator.add), '-': (1, operator.sub),
    '*': (2, operator.mul), '/': (2, operator.truediv),
    '**': (3, pow),
}

class Calculator:
    '''Evaluates one line at a time.'''
    prompt = '> '

    def __init__(self):
        self.names = {'pi': 3.141_592, 'e': 2.718e0}; self.tokens = []

    def tokenize(self, line):
        at = 0
        while at < len(line.rstrip()):
            match = TOKEN.match(line, at)
            if not match: raise SyntaxError('unexpected %r at column %d' % (line[at], at + 1))
            kind = match.lastgroup
            yield kind, match[kind]
            at = match.end()

    def peek(self): return self.tokens[0][1] if self.tokens else None

    def expression(self, minimum=1):
        left = self.operand()
        while True:
            entry = OPERATORS.get(self.peek())
            if entry is None or entry[0] < minimum:
                return left
            level, function = entry
            symbol = self.tokens.pop(0)[1]
            right = self.expression(level + (symbol != '**'))
            left = function(left, right)

    def operand(self):
        if not self.tokens:
            raise SyntaxError('unexpected end')
        kind, text = self.tokens.pop(0)
        if kind == 'number':
            return float(text)
        elif kind == 'name':
            return self.names[text]
        elif text == '-':
            return -self.expression(3)
        elif text == '(':
            value = self.expression()
            if self.peek() != ')':
                raise SyntaxError("missing ')'")
            del self.tokens[0]
            return value
        raise SyntaxError(text)

    def run(self, line):
        self.tokens = list(self.tokenize(line))
        target = None
        if [kind for kind, _ in self.tokens[:2]] == ['name', 'op'] \
                and self.tokens[1][1] == '=':
            target = self.tokens[0][1]
            self.tokens = self.tokens[2:]
        value = self.expression()
        if self.tokens:
            raise SyntaxError('unexpected ' + self.tokens[0][1])
        if target:
            self.names[target] = value
        return value

def main(calculator=Calculator()):
    while 1:
        try:
            line = input(calculator.prompt)
        except EOFError:
            print()
            break
        if not line.strip():
            continue
        try:
            print(calculator.run(line))
        except (SyntaxError, ZeroDivisionError) as error:
            print('error:', error)
        except KeyError as error: print('unknown name', *error.args)
        else:
            calculator.names['_'] = 0

def check():
    calculator, cases = Calculator(), [('1 + 2 * 3', 7), ('2 ** 3 ** 2', 512), ('-(4 - 1 - 1)', -2)]
    assert all(abs(calculator.run(a) - b) < 1e-9 for a, b in cases), \
        'wrong result'

if __name__ == '__main__': check(); main()
