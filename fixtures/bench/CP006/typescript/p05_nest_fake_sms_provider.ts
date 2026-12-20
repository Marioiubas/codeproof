import { Injectable, Logger, Module } from "@nestjs/common";
import { SmsService } from "./sms/sms.service";
import { OtpController } from "./otp/otp.controller";

@Injectable()
export class FakeSmsService {
  private readonly logger = new Logger(FakeSmsService.name);

  async send(phone: string, text: string): Promise<{ delivered: boolean }> {
    this.logger.log(`SMS to ${phone}: ${text}`);
    return { delivered: true };
  }
}

@Module({
  controllers: [OtpController],
  providers: [{ provide: SmsService, useClass: FakeSmsService }],
})
export class AppModule {}
