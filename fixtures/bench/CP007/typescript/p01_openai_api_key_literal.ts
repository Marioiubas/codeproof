import OpenAI from "openai";

const openai = new OpenAI({
  apiKey: "sk-proj-2bench2FAKE2typescript2corpus2value22222222222222",
});

export async function draftReply(ticket: string): Promise<string> {
  const completion = await openai.chat.completions.create({
    model: "gpt-4o-mini",
    messages: [
      { role: "system", content: "Draft a polite support reply." },
      { role: "user", content: ticket },
    ],
  });
  return completion.choices[0]?.message.content ?? "";
}
