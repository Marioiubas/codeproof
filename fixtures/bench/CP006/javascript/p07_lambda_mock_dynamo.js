const { DynamoDBClient, GetItemCommand } = require("@aws-sdk/client-dynamodb");

const mockDynamo = {
  items: new Map([["u-1", { id: "u-1", plan: "pro" }]]),
  async get(id) {
    return this.items.get(id) ?? null;
  },
};

const client = new DynamoDBClient({});

async function loadAccount(id) {
  if (process.env.STAGE !== "prod") {
    return mockDynamo.get(id);
  }
  const out = await client.send(new GetItemCommand({ TableName: "accounts", Key: { id: { S: id } } }));
  return out.Item ? { id, plan: out.Item.plan.S } : null;
}

exports.handler = async (event) => {
  const account = await loadAccount(event.pathParameters.id);
  return { statusCode: account ? 200 : 404, body: JSON.stringify(account) };
};
