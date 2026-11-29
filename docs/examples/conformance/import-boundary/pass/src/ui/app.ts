import { format } from "../shared/format";
import { rows } from "./db/rows";
// Never write: import { query } from "../db/client";
export const help = 'UI code must not import from "../db/client"';
export const view = () => format(rows());
