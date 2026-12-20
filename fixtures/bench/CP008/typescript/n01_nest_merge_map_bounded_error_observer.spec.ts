import { EMPTY, Subject } from 'rxjs';
import { mergeMapBounded } from '../../utils/merge-map-bounded.util.js';

describe('mergeMapBounded', () => {
  it('should not grow the stack when the waiting values complete synchronously', () => {
    const source$ = new Subject<number>();
    const blocker$ = new Subject<never>();
    const onError = vi.fn();
    let projected = 0;

    source$
      .pipe(
        mergeMapBounded(value => {
          projected++;
          return value === 0 ? blocker$ : EMPTY;
        }, 1),
      )
      .subscribe({ error: onError });

    const size = 100_000;
    for (let value = 0; value <= size; value++) {
      source$.next(value);
    }
    expect(projected).toBe(1);

    blocker$.complete();
    expect(projected).toBe(size + 1);
    expect(onError).not.toHaveBeenCalled();
  });
});
