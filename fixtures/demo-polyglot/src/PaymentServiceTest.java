public class PaymentServiceTest {
    // @req(POLY-03)
    @Test
    void rejectsZeroAmount() {
        PaymentService svc = new PaymentService();
        assertFalse(svc.isValidAmount(0));
        assertTrue(svc.isValidAmount(100));
    }

    @Test
    @Disabled("pending sandbox")
    void skippedBatchSettlement() {
        assertTrue(true);
    }
}
