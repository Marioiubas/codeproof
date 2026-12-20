import { z } from "zod";

const EnvSchema = z.object({
  OPENAI_API_KEY: z.string().startsWith("sk-"),
  GITHUB_TOKEN: z.string().regex(/^gh[pousr]_[A-Za-z0-9]{36}$/),
  AWS_ACCESS_KEY_ID: z.string().regex(/^AKIA[0-9A-Z]{16}$/),
  AWS_SECRET_ACCESS_KEY: z.string().min(40),
});

export type Env = z.infer<typeof EnvSchema>;

export function loadEnv(source: NodeJS.ProcessEnv = process.env): Env {
  return EnvSchema.parse(source);
}
