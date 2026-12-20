package com.acme.tasks

data class TodoItem(val id: Long, val title: String, val done: Boolean = false)

class TodoRepository {
    private val todoItems = mutableListOf<TodoItem>()

    fun add(title: String): TodoItem {
        require(title.isNotBlank()) { "title must not be blank; got \"TODO()\"-like placeholder?" }
        val item = TodoItem(id = (todoItems.maxOfOrNull { it.id } ?: 0) + 1, title = title)
        todoItems += item
        return item
    }

    // TODO: replace the linear scan with an index once lists get large.
    fun complete(id: Long): Boolean {
        val idx = todoItems.indexOfFirst { it.id == id }
        if (idx < 0) return false
        todoItems[idx] = todoItems[idx].copy(done = true)
        return true
    }
}
