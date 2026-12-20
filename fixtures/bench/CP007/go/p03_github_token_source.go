package main

import (
	"context"
	"log"

	"github.com/google/go-github/v62/github"
	"golang.org/x/oauth2"
)

func main() {
	ctx := context.Background()
	ts := oauth2.StaticTokenSource(&oauth2.Token{
		AccessToken: "ghp_1FAKEbench0release0bot0token00000000",
	})
	client := github.NewClient(oauth2.NewClient(ctx, ts))
	rel, _, err := client.Repositories.GetLatestRelease(ctx, "acme", "widgets")
	if err != nil {
		log.Fatal(err)
	}
	log.Printf("latest release: %s", rel.GetTagName())
}
