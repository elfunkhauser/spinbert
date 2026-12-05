// Discovery-order IDs from older versions cannot identify a specific device.
export const isRememberableId = (id: unknown): id is string =>
  typeof id === "string" && id !== "" && !/^device-\d+$/.test(id);
