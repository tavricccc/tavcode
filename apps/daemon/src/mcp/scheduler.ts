function matchCronField(expr: string, value: number, min: number, max: number): boolean {
  const parts = expr.split(",");
  for (const raw of parts) {
    const part = raw.trim();
    if (!part) continue;
    let step = 1;
    let rangePart = part;
    const slashIdx = part.indexOf("/");
    if (slashIdx !== -1) {
      step = Number(part.slice(slashIdx + 1));
      if (!Number.isInteger(step) || step <= 0) return false;
      rangePart = part.slice(0, slashIdx);
    }
    if (rangePart === "*") {
      if ((value - min) % step === 0) return true;
      continue;
    }
    const dashIdx = rangePart.indexOf("-");
    if (dashIdx !== -1) {
      const start = Number(rangePart.slice(0, dashIdx));
      const end = Number(rangePart.slice(dashIdx + 1));
      if (!Number.isInteger(start) || !Number.isInteger(end) || start < min || end > max || start > end) {
        return false;
      }
      if (value >= start && value <= end && (value - start) % step === 0) return true;
      continue;
    }
    const single = Number(rangePart);
    if (!Number.isInteger(single) || single < min || single > max) return false;
    if (value === single) return true;
  }
  return false;
}

/**
 * Computes the next matching Date strictly after `fromDate` for a standard 5-field cron expression
 * (`minute hour dayOfMonth month dayOfWeek`), using local time.
 */
export function computeNextCronRun(cronExpr: string, fromDate = new Date()): Date | null {
  const fields = cronExpr.trim().split(/\s+/);
  if (fields.length !== 5) return null;
  const [minF, hourF, domF, monthF, dowF] = fields;

  // Validate syntax quickly by probing bounds
  if (
    !fields.every((f) => /^[0-9*,/-]+$/.test(f))
  ) {
    return null;
  }

  const cursor = new Date(fromDate.getTime());
  cursor.setSeconds(0, 0);
  cursor.setMinutes(cursor.getMinutes() + 1);

  const maxMinutes = 366 * 24 * 60;
  for (let i = 0; i < maxMinutes; i += 1) {
    const m = cursor.getMinutes();
    const h = cursor.getHours();
    const dom = cursor.getDate();
    const mon = cursor.getMonth() + 1;
    const dow = cursor.getDay();

    if (
      matchCronField(monthF, mon, 1, 12) &&
      matchCronField(domF, dom, 1, 31) &&
      matchCronField(dowF, dow, 0, 6) &&
      matchCronField(hourF, h, 0, 23) &&
      matchCronField(minF, m, 0, 59)
    ) {
      return cursor;
    }
    cursor.setMinutes(cursor.getMinutes() + 1);
  }
  return null;
}
