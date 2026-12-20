import logging

from django.contrib.auth import get_user_model
from django.http import JsonResponse
from django.views.decorators.http import require_POST

from .otp import issue_code

logger = logging.getLogger(__name__)


def _fake_send_sms(phone: str, message: str) -> bool:
    logger.info("SMS to %s: %s", phone, message)
    return True


@require_POST
def request_login_code(request):
    user = get_user_model().objects.get(phone=request.POST["phone"])
    code = issue_code(user)
    sent = _fake_send_sms(user.phone, f"Your login code is {code}")
    return JsonResponse({"sent": sent})
