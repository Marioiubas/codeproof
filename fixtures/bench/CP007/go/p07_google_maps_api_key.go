package geo

import (
	"context"

	"googlemaps.github.io/maps"
)

type Geocoder struct {
	client *maps.Client
}

func NewGeocoder() (*Geocoder, error) {
	c, err := maps.NewClient(maps.WithAPIKey("AIzaSyFAKEbench0maps0key0000000000000"))
	if err != nil {
		return nil, err
	}
	return &Geocoder{client: c}, nil
}

func (g *Geocoder) Lookup(ctx context.Context, address string) ([]maps.GeocodingResult, error) {
	return g.client.Geocode(ctx, &maps.GeocodingRequest{Address: address})
}
