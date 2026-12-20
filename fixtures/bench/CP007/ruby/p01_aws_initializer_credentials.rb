# frozen_string_literal: true

require 'aws-sdk-s3'

Aws.config.update(
  region: 'us-east-1',
  credentials: Aws::Credentials.new(
    'AKIA0FAKE0BENCH0RUBY',
    'Rb3nchF4keRuby0S3cr3tAcc3ssK3y0000000000'
  )
)

S3_BUCKET = Aws::S3::Resource.new.bucket('shop-uploads-production')
