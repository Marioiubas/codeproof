describe("Dialog.close", () => {

    it("ignores when element is null or undefined", async function () {
        new Dialog(null).close();
        expect(true).toBe(true);
        new Dialog(undefined).close();
        expect(true).toBe(true);
    });
});
