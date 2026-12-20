export function inQuietHours(hour, start = 22, end = 7) {
  if (start > end) {
    return hour >= start || hour < end;
  }
  return hour >= start && hour < end;
}

export function shouldDeliver(message, hour) {
  return message.urgent || !inQuietHours(hour);
}
