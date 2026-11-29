# Top-level blocks with zero, one and two labels.
terraform {
  required_version = ">= 1.6"
}

provider "cloud" {
  region = "eu-west"
}

module "vpc" {
  source  = "acme/vpc/cloud"
  version = "1.2.0"
}

module "dns" {
  source = "acme/dns/cloud"
}

resource "storage_bucket" "logs" {
  name = "acme-logs"
  acl  = "private"
  tags = {
    team          = "core"
    "cost-center" = "42"
  }
}

resource "storage_bucket" "public" {
  name = "acme-site"
  acl  = "public-read"
}

resource "queue" "jobs" {
  retention = 7
}
