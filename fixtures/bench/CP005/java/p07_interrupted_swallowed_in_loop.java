package com.example.jobs;

import java.util.concurrent.BlockingQueue;

public class JobWorker implements Runnable {
    private final BlockingQueue<Runnable> queue;
    private volatile boolean running = true;

    public JobWorker(BlockingQueue<Runnable> queue) {
        this.queue = queue;
    }

    @Override
    public void run() {
        while (running) {
            try {
                Runnable job = queue.take();
                job.run();
            } catch (InterruptedException e) {
            }
        }
    }

    public void stop() {
        running = false;
    }
}
