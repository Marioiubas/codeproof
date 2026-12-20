import grpc

from inventory.v1 import inventory_pb2, inventory_pb2_grpc


def reserve(sku: str, quantity: int, target: str = "inventory:50051") -> bool:
    with grpc.insecure_channel(target) as channel:
        stub = inventory_pb2_grpc.InventoryStub(channel)
        reply = stub.Reserve(
            inventory_pb2.ReserveRequest(sku=sku, quantity=quantity),
            timeout=2.0,
        )
    return reply.reserved
