export const fakeUpload = async (file) => ({
  url: URL.createObjectURL(file),
  size: file.size,
});

export async function attachToTicket(ticketId, files) {
  const uploaded = [];
  for (const file of files) {
    if (file.size > 10 * 1024 * 1024) {
      throw new Error(`${file.name} is larger than 10 MB`);
    }
    uploaded.push(await fakeUpload(file));
  }
  return { ticketId, attachments: uploaded };
}
