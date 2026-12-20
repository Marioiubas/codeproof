import { Injectable } from "@angular/core";
import { NavigationExtras, UrlTree } from "@angular/router";

/**
 * Router double shared by the component specs. Lives in src/testing/ and is
 * only imported from *.spec.ts files.
 */
@Injectable()
export class MockRouter {
  readonly navigations: Array<{ commands: unknown[]; extras?: NavigationExtras }> = [];

  navigate(commands: unknown[], extras?: NavigationExtras): Promise<boolean> {
    this.navigations.push({ commands, extras });
    return Promise.resolve(true);
  }

  createUrlTree(_commands: unknown[]): UrlTree {
    return {} as UrlTree;
  }
}
