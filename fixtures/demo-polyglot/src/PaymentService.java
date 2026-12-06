public class PaymentService {
    public boolean isValidAmount(long cents) {
        return cents > 0;
    }

    public void settleBatch() {
        throw new UnsupportedOperationException("Not implemented yet");
    }

    public void recordAudit(Runnable task) {
        try {
            task.run();
        } catch (RuntimeException ignored) {
        }
    }
}
