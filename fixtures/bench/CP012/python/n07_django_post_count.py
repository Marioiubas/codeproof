from django.test import TestCase
from django.urls import reverse

from shop.models import Order


class CreateOrderViewTests(TestCase):
    def test_post_creates_order(self):
        self.client.post(
            reverse("orders:create"),
            data={"sku": "mug-01", "qty": 2},
        )

        self.assertEqual(Order.objects.count(), 1)
        self.assertEqual(Order.objects.get().qty, 2)
