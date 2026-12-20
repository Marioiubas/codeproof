package main

import (
	"flag"
	"fmt"
)

func main() {
	n := flag.Int("n", 100, "requests to send")
	flag.Parse()
	fmt.Printf("would send %d requests\n", *n)
}
