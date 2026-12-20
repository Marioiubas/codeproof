using OpenAI.Chat;

namespace Acme.Support;

public class ReplyDrafter
{
    private readonly ChatClient _chat = new(
        model: "gpt-4o-mini",
        apiKey: "sk-7bench7FAKE7csharp7chat7client7value77777777777777");

    public async Task<string> DraftAsync(string ticket)
    {
        ChatCompletion completion = await _chat.CompleteChatAsync(
            new SystemChatMessage("Draft a polite support reply."),
            new UserChatMessage(ticket));
        return completion.Content[0].Text;
    }
}
