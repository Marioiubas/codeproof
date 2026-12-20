import { createStore } from "redux";

/**
 * Store factory for component tests: records dispatched actions instead of
 * reducing them. Only imported by *.test.jsx files.
 */
export function mockStore(initialState = {}) {
  const actions = [];
  const store = createStore((state = initialState) => state);
  return {
    ...store,
    dispatch(action) {
      actions.push(action);
      return action;
    },
    getActions() {
      return actions;
    },
  };
}
