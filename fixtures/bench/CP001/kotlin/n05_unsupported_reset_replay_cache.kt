package kotlinx.coroutines.flow

private class StateFlowImpl<T>(initialState: Any) : MutableStateFlow<T> {
    override suspend fun emit(value: T) {
        this.value = value
    }

    @Suppress("UNCHECKED_CAST")
    override fun resetReplayCache() {
        throw UnsupportedOperationException("MutableStateFlow.resetReplayCache is not supported")
    }
}
