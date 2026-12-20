import { ChatClientFactory, ChatClient } from "./client";

    const options = {};
    const logMetaData = {};
    var { client: chatClient } = ChatClientFactory.getCachedClient(options, logMetaData);

    describe("DescribeView", () => {
      test("No errors thrown in happy case", async () => {
        expect(chatClient.describeView("token", "type")).resolves.toEqual({});
      });
      test("Promise rejects in error case", async () => {
        jest.spyOn(chatClient, "_sendRequest").mockRejectedValueOnce(new Error());
        expect(chatClient.describeView("token", "type")).rejects.toThrow();
      });
});
