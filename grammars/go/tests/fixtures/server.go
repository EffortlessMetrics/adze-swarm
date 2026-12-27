// Package inventory serves a small stock list over HTTP.
package inventory

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"sync"
	"time"

	_ "embed"
	str "strings"
)

import . "math"

const defaultTimeout = 5 * time.Second

const (
	StatusUnknown Status = iota
	StatusActive
	StatusRetired

	maxItems, minItems = 1 << 10, 1
)

var (
	ErrNotFound = errors.New("item not found")
	started     time.Time
	width, height float64 = Pi, Pi / 2
)

type Status int

type (
	Item struct {
		ID, SKU  string `json:"id"`
		Quantity int    `json:"quantity,omitempty"`
		Tags     []string
		*Audit
		sync.Mutex
	}

	// Store keeps items.
	Store interface {
		fmt.Stringer
		Get(ctx context.Context, id string) (*Item, error)
		Put(context.Context, *Item) error
		Close()
	}

	Handler = func(http.ResponseWriter, *http.Request) error
)

type Audit struct{}

type memoryStore struct {
	mu    sync.RWMutex
	items map[string]*Item
}

func NewStore(items ...*Item) *memoryStore {
	s := &memoryStore{items: make(map[string]*Item, len(items))}
	for _, item := range items {
		s.items[item.ID] = item
	}
	return s
}

func (s *memoryStore) Get(ctx context.Context, id string) (item *Item, err error) {
	s.mu.RLock()
	defer s.mu.RUnlock()

	if item, ok := s.items[id]; ok && item.Quantity > 0 {
		return item, nil
	} else if err := ctx.Err(); err != nil {
		return nil, fmt.Errorf("get %q: %w", id, err)
	} else {
		return nil, ErrNotFound
	}
}

func (*memoryStore) Close() {}

func (s Status) String() string {
	switch s {
	case StatusActive:
		return "active"
	case StatusUnknown, StatusRetired:
		fallthrough
	default:
		return str.ToLower(fmt.Sprint(int(s)))
	}
}

func Serve(addr string, store Store) error {
	mux := http.NewServeMux()
	mux.HandleFunc("/items/", func(w http.ResponseWriter, r *http.Request) {
		id := r.URL.Path[len("/items/"):]
		item, err := store.Get(r.Context(), id)
		switch {
		case errors.Is(err, ErrNotFound):
			http.Error(w, err.Error(), http.StatusNotFound)
			return
		case err != nil:
			http.Error(w, "internal error", 500)
			return
		}
		w.Header().Set("Content-Type", "application/json")
		if err := json.NewEncoder(w).Encode(item); err != nil {
			fmt.Println(err)
		}
	})
	server := &http.Server{
		Addr:        addr,
		Handler:     mux,
		ReadTimeout: defaultTimeout,
	}
	return server.ListenAndServe()
}
