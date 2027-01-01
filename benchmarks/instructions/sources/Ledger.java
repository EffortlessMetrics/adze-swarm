package com.example.ledger;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.function.Predicate;
import static java.util.stream.Collectors.toList;

/** Keeps the entries of several accounts. */
public final class Ledger<T extends Comparable<T>> implements AutoCloseable {
    private static final int LIMIT = 1_000;
    private final Map<String, List<Entry<T>>> accounts = new HashMap<>();
    private volatile boolean open = true;

    public enum Kind { CREDIT, DEBIT, TRANSFER }

    /** One line in an account. */
    public static class Entry<V> {
        final Kind kind;
        final long cents;
        final V key;

        Entry(Kind kind, long cents, V key) {
            this.kind = kind;
            this.cents = cents < 0 ? -cents : cents;
            this.key = key;
        }

        @Override
        public String toString() {
            return "Entry(" + kind + ", " + cents / 100 + '.' + cents % 100 + ")";
        }
    }

    public void add(String account, Entry<T> entry) throws IllegalStateException {
        if (!open || entry == null) {
            throw new IllegalStateException("closed: " + account);
        }
        List<Entry<T>> entries = accounts.computeIfAbsent(account, name -> new ArrayList<>());
        if (entries.size() >= LIMIT) {
            entries.remove(0);
        }
        entries.add(entry);
    }

    public long balance(String account) {
        long total = 0L;
        for (Entry<T> entry : accounts.getOrDefault(account, List.of())) {
            switch (entry.kind) {
                case CREDIT:
                    total += entry.cents;
                    break;
                case DEBIT:
                case TRANSFER:
                    total -= entry.cents;
                    break;
                default:
                    assert false : "unknown kind";
            }
        }
        return total;
    }

    public List<Entry<T>> find(Predicate<? super Entry<T>> wanted) {
        return accounts.values().stream()
            .flatMap(List::stream)
            .filter(wanted.and(entry -> entry.key != null))
            .sorted((a, b) -> a.key.compareTo(b.key))
            .collect(toList());
    }

    protected int[][] histogram(int width, double... edges) {
        int[][] counts = new int[width][edges.length + 1];
        int row = 0;
        while (row < width) {
            for (int i = 0, j = edges.length; i < j; i++, j--) {
                counts[row][i] = (int) Math.round(edges[i] * 1.5e2) << 2 & 0xFF;
                counts[row][j] ^= counts[row][i] >>> 1;
            }
            row++;
        }
        do {
            row -= 1;
        } while (row > 0 && counts[row][0] == 0);
        return counts;
    }

    @SuppressWarnings({"unchecked", "rawtypes"})
    public static void main(String[] args) {
        try (Ledger<String> ledger = new Ledger<>()) {
            ledger.add("cash", new Entry<>(Kind.CREDIT, 12_50, "opening"));
            ledger.add("cash", new Entry<>(Kind.DEBIT, 3_99, args.length > 0 ? args[0] : "tea"));
            System.out.printf("%d%n", ledger.balance("cash"));
        } catch (IllegalStateException | ArithmeticException problem) {
            // Nothing else can fail here.
            System.err.println(problem.getMessage());
        } finally {
            System.out.flush();
        }
    }

    @Override
    public void close() {
        synchronized (accounts) {
            open = false;
            accounts.clear();
        }
    }
}
