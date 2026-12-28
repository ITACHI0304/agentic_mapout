// Compile against declarations emitted from the disposable checkout.
import { findFirst, findLast, findFirstIdx, findLastIdx } from './base/common/arraysFind.js';
import { findAsync } from './base/common/arrays.js';

declare const values: readonly (string | number)[];
const stringOnly = (value: string | number): value is string => typeof value === 'string';
const first: string | undefined = findFirst(values, stringOnly, 0, 2);
const last: string | undefined = findLast(values, stringOnly, 1, -1);
const legacy: string | undefined = findFirst(values, stringOnly);
const index: number = findFirstIdx(values, stringOnly, 0, 2);
const reverse: number = findLastIdx(values, stringOnly, 1, -1);
const pending: Promise<string | number | undefined> = findAsync(values, async () => true, 0, 2);
// @ts-expect-error The guard excludes numbers and must not yield any.
const wrong: number | undefined = findLast(values, stringOnly, 1, -1);
