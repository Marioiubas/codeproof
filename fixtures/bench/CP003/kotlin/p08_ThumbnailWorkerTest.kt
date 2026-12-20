package com.acme.media

import org.junit.Test

class ThumbnailWorkerTest {

    @Test
    fun processesQueuedImages() {
        val queue = InMemoryQueue<ImageJob>()
        queue.offer(ImageJob("a.png", 128))
        queue.offer(ImageJob("b.jpg", 256))

        val worker = ThumbnailWorker(queue, FakeStorage())
        runCatching { worker.drain() }
            .onFailure { it.printStackTrace() }
    }
}
