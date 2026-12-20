import type { Request, Response } from 'express'
import { auditLog } from '../audit/log'
import { deleteAccount } from '../accounts/service'

export async function deleteAccountHandler(req: Request, res: Response): Promise<void> {
  const userId = req.params.id
  await deleteAccount(userId)
  auditLog.write({ action: 'account.delete', userId }).catch(() => {})
  res.status(204).end()
}
