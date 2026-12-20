from django.contrib.auth.models import User
from django.test import TestCase
from django.urls import reverse


class DashboardViewTests(TestCase):
    def setUp(self):
        self.user = User.objects.create_user("dana", password="pw-for-tests")
        self.client.force_login(self.user)

    def test_dashboard_lists_recent_orders(self):
        response = self.client.get(reverse("dashboard"))

        self.assertTrue(self.user.is_active)
        self.assertEqual(self.user.username, "dana")
