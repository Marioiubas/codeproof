export interface SearchIndex {
  index(doc: { id: string; body: string }): Promise<void>
  remove(id: string): Promise<void>
  query(text: string): Promise<string[]>
}

export class MeiliSearchIndex implements SearchIndex {
  constructor(private readonly client: MeiliClient, private readonly name: string) {}

  async index(doc: { id: string; body: string }): Promise<void> {
    await this.client.index(this.name).addDocuments([doc])
  }

  async remove(id: string): Promise<void> {}

  async query(text: string): Promise<string[]> {
    const res = await this.client.index(this.name).search(text)
    return res.hits.map((h: { id: string }) => h.id)
  }
}
