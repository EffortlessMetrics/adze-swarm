'use strict';

import fs, { readFile as read, writeFile } from 'node:fs/promises';
import * as path from 'node:path';
import './side-effect.js';

/**
 * A shopping cart. Prices are in cents.
 */
export class Cart extends Base {
  #items = new Map();
  static defaultCurrency = 'USD';
  total;

  static {
    Cart.instances = 0;
  }

  constructor(options = {}) {
    super(options);
    this.currency = options.currency || Cart.defaultCurrency;
    this.onChange = options.onChange ?? null;
    Cart.instances += 1;
  }

  static from(json) {
    const cart = new Cart();
    for (const { sku, price, quantity = 1 } of JSON.parse(json).items) {
      cart.add(sku, price, quantity);
    }
    return cart;
  }

  get size() {
    return this.#items.size;
  }

  set discount(value) {
    if (value < 0 || value > 1) {
      throw new RangeError(`Bad discount: ${value}`);
    } else if (value === 1) {
      console.warn('Everything is free');
    } else {
      this._discount = value;
    }
  }

  add(sku, price, quantity = 1) {
    const existing = this.#items.get(sku);
    if (existing) {
      existing.quantity += quantity;
    } else {
      this.#items.set(sku, { sku, price, quantity });
    }
    this.onChange?.(this);
    return this;
  }

  subtotal() {
    return [...this.#items.values()]
      .filter((item) => item.quantity > 0)
      .map(({ price, quantity }) => price * quantity)
      .reduce((sum, value) => sum + value, 0);
  }

  async save(file, ...rest) {
    const data = JSON.stringify({ items: [...this.#items.values()] }, null, 2);
    try {
      await writeFile(path.join(process.cwd(), file), data);
    } catch (error) {
      if (error.code !== 'ENOENT') throw error;
      return false;
    } finally {
      this.dirty = false;
    }
    return true;
  }

  *[Symbol.iterator]() {
    yield* this.#items.values();
  }
}

export const formatPrice = (cents, currency = 'USD') =>
  `${currency} ${(cents / 100).toFixed(2)}`;

export default Cart;
