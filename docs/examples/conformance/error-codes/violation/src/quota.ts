import { AppError } from "./errors";

export function spend(left: number): void {
  if (left < 0) throw new AppError("E_QUOTA");
}
