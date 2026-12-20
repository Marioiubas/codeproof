import { PutObjectCommand, S3Client } from "@aws-sdk/client-s3";

const s3 = new S3Client({
  region: "ap-southeast-2",
  credentials: {
    accessKeyId: "AKIA5FAKE0BENCH0TSCR",
    secretAccessKey: "Tb3nchF4keTyp3Scr1ptS3cr3t00000000000000",
  },
});

export async function storeAvatar(userId: string, body: Uint8Array): Promise<string> {
  const key = `avatars/${userId}.png`;
  await s3.send(new PutObjectCommand({ Bucket: "app-avatars", Key: key, Body: body }));
  return key;
}
