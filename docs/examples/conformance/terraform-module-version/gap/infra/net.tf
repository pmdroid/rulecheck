module "vpc" {
  source  = "acme/vpc/cloud"
  version = "1.2.0"
}

module "peering" {
  source = "acme/peering/cloud"
}
