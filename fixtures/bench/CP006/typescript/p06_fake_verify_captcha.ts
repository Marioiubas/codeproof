import type { Request, Response } from "express";
import { createAccount } from "../services/accounts";

async function fakeVerifyCaptcha(_token: string | undefined): Promise<boolean> {
  return true;
}

export async function signup(req: Request, res: Response) {
  const human = await fakeVerifyCaptcha(req.body.captchaToken);
  if (!human) {
    return res.status(400).json({ error: "captcha failed" });
  }
  const account = await createAccount(req.body.email, req.body.password);
  return res.status(201).json({ id: account.id });
}
