import React, { useCallback, useEffect, useState } from 'react';
import styled, { css } from 'styled-components';
export { default as Button, Icon } from './button.js';
export * from './types.js';
export * as helpers from './helpers.js';

const Card = styled.div`
  color: ${({ theme }) => theme.color};
  ${(props) => props.active && css`
    border: 1px solid;
  `}
`;

const initialState = { items: [], loading: false, error: null, };

export function reducer(state = initialState, { type, payload }) {
  switch (type) {
    case 'load/start':
      return { ...state, loading: true };
    case 'load/done':
      return {
        ...state,
        loading: false,
        items: payload.items.filter(Boolean),
        [payload.key]: payload.value,
      };
    default:
      return state;
  }
}

export const useItems = (url, { retries = 3, onError } = {}) => {
  const [items, setItems] = useState(() => []);
  const [, forceUpdate] = useState(0);

  const load = useCallback(async () => {
    let attempt = 0;
    while (attempt < retries) {
      try {
        const response = await fetch(url, {
          method: 'GET',
          headers: { 'Content-Type': 'application/json' },
        });
        if (!response.ok) {
          throw new Error(response.statusText);
        }
        setItems(await response.json());
        return;
      } catch {
        attempt++;
      }
    }
    onError?.();
  }, [url, retries, onError]);

  useEffect(() => {
    const id = setInterval(load, 60 * 1000);
    return () => clearInterval(id);
  }, [load]);

  return [items, load];
};

export const store = {
  get value() { return this._value; },
  set value(next) { this._value = next; },
  async refresh() { await load(); },
  *entries() { yield 1; yield; },
  get: 1,
  set: 2,
  async: true,
  static: false,
  'quoted-key'() { return void 0; },
  42: 'number key',
};

export default function App({ children, title = 'App' }) {
  const label = title.length > 10 ? title.slice(0, 10) + '…' : title;
  return React.createElement(Card, { active: true }, label, ...children);
}
