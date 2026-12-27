const express = require('express');
const { Pool } = require('pg');

const PORT = process.env.PORT || 3000;
const MASK = 0xff;
const LIMIT = 1_000_000;
const app = express();
const pool = new Pool({ connectionString: process.env.DATABASE_URL });

const EMAIL = /^[\w.+-]+@[a-z\d-]+(\.[a-z\d-]+)*$/i;
const PATH = /\/users\/(\d+)\/?/g;

app.use(express.json());

const wrap = fn => (req, res, next) => fn(req, res, next).catch(next);
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));

app.get('/users/:id', wrap(async (req, res) => {
  const { id } = req.params;
  const { rows: [user] } = await pool.query('SELECT * FROM users WHERE id = $1', [id]);
  if (!user) {
    return res.status(404).json({ error: `No user ${id}` });
  }
  const url = `${req.protocol}://${req.get('host')}//files/${user.name ? `@${user.name}` : 'anonymous'}`;
  res.json({ ...user, url, admin: user.role === 'admin', tags: user.tags?.[0]?.name ?? 'none' });
}));

app.post('/users', wrap(async function create(req, res) {
  const { email, name = 'Anonymous', ...rest } = req.body;
  if (!EMAIL.test(email)) {
    res.status(400).send('Invalid email');
    return;
  }
  const ratio = rest.a / rest.b / 2; // two divisions, not a regular expression
  let first, second;
  [first, second] = [second, first];
  ({ first, second } = rest);
  const flags = (rest.flags & MASK) | (1 << 3) ^ ~second;
  const result = await Promise.all([1, 2, 3].map(async (n) => {
    await sleep(n * 100);
    return n ** 2;
  }));
  res.status(201).json({ email, name, ratio, flags, result });
}));

async function* pages(client) {
  let cursor = null;
  do {
    const page = await client.next({ cursor });
    yield page.items;
    cursor = page.cursor;
  } while (cursor !== null);
}

(async () => {
  for await (const items of pages(app)) {
    console.log(items.length);
  }
  const { default: chalk } = await import('chalk');
  const price = `Costs $5 or \`more\` \${not} C:\\dir\n`;
  app.listen(PORT, () => {
    console.log(chalk.green(`Listening on ${PORT}`), price);
  });
})();
