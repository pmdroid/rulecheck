import { AppError } from "./errors";

export function login(ok: boolean): void {
  if (!ok) throw new AppError("E_AUTH");
}
