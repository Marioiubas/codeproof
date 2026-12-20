import { configureStore } from '@reduxjs/toolkit';
import { todosReducer, addTodo } from '../src/store/todos';

describe('todos slice', () => {
  it('appends a todo', () => {
    const store = configureStore({ reducer: { todos: todosReducer } });

    store.dispatch(addTodo('write tests'));

    expect(store.getState().todos).toEqual([{ text: 'write tests', done: false }]);
  });
});
