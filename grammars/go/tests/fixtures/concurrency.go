package concurrency

import (
	"sync"
	"time"
)

type job struct{ id int }

type worker func(<-chan job, chan<- int) (done bool)

func produce(n int) <-chan job {
	out := make(chan job, n)
	go func() {
		defer close(out)
		for i := 0; i < n; i++ {
			out <- job{id: i}
		}
	}()
	return out
}

func consume(jobs <-chan job, results chan<- int, stop chan struct{}) {
	timeout := time.After(100 * time.Millisecond)
outer:
	for {
		select {
		case j, ok := <-jobs:
			if !ok {
				break outer
			}
			results <- j.id * j.id
		case <-timeout:
			return
		case stop <- struct{}{}:
			continue outer
		case last = <-pending[0]:
		default:
			time.Sleep(1)
		}
	}
	close(results)
}

func run(workers int) (sum int) {
	var wg sync.WaitGroup
	results := make(chan int)
	for range workers {
		wg.Add(1)
		go func(id int) {
			defer wg.Done()
			consume(produce(id), results, nil)
		}(workers)
	}
	for r := range results {
		sum += r
	}
	{
		x, y := 1, 2
		x, y = y, x
		x--
		_ = -<-chans[x] + *p*^y
	}
	if sum == 0 {
		goto done
	}
	sum++
done:
	return sum
}
