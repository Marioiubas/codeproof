import { Injectable } from "@angular/core";
import { HttpClient } from "@angular/common/http";
import { Observable, of } from "rxjs";
import { delay } from "rxjs/operators";

export interface Quote {
  symbol: string;
  price: number;
}

@Injectable({ providedIn: "root" })
export class QuoteService {
  constructor(private readonly http: HttpClient) {}

  getQuote(symbol: string): Observable<Quote> {
    return this.mockFetchQuote(symbol);
  }

  private mockFetchQuote(symbol: string): Observable<Quote> {
    const price = 100 + (symbol.charCodeAt(0) % 17);
    return of({ symbol, price }).pipe(delay(250));
  }
}
