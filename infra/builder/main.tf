terraform {
  required_providers {
    proxmox = {
      source  = "bpg/proxmox"
      version = "0.109.0"
    }
  }
}

variable "proxmox_endpoint" { type = string }
variable "proxmox_api_token" {
  type      = string
  sensitive = true
}

provider "proxmox" {
  endpoint  = var.proxmox_endpoint
  api_token = var.proxmox_api_token
  insecure  = false
  ssh {
    username    = "root"
    agent       = false
    private_key = file(pathexpand("~/.ssh/id_ed25519"))
  }
}

resource "proxmox_download_file" "debian" {
  node_name          = "server"
  datastore_id       = "local"
  content_type       = "import"
  file_name          = "wasos-debian-13-generic-amd64.qcow2"
  url                = "https://cloud.debian.org/images/cloud/trixie/latest/debian-13-generic-amd64.qcow2"
  checksum_algorithm = "sha512"
  checksum           = "9f1a8c1fbca490070086a4c815400a9e6da6815aabe14cc855f295177feb51b4d24eb88beeafcd8979231f7b0571b03cea264aa4a1c4eb8e18fcbcf8fb953c96"
  overwrite          = false
}

resource "proxmox_virtual_environment_file" "init" {
  node_name    = "server"
  datastore_id = "HDD-P"
  content_type = "snippets"
  source_raw {
    file_name = "wasos-builder-270.yaml"
    data      = <<-CLOUD
      #cloud-config
      hostname: wasos-builder
      ssh_pwauth: false
      users:
        - name: anibalos
          groups: sudo
          shell: /bin/bash
          sudo: ALL=(ALL) NOPASSWD:ALL
          ssh_authorized_keys:
            - ${trimspace(file(pathexpand("~/.ssh/id_ed25519.pub")))}
      package_update: true
      packages: [qemu-guest-agent, python3, sudo]
      runcmd:
        - systemctl enable --now qemu-guest-agent
    CLOUD
  }
}

resource "proxmox_virtual_environment_vm" "builder" {
  node_name = "server"
  vm_id     = 270
  name      = "wasos-builder"
  tags      = ["debian", "terraform", "wasos"]
  machine   = "q35"
  on_boot   = false
  cpu {
    cores = 24
    type  = "host"
  }
  memory { dedicated = 65536 }
  agent {
    enabled = true
    timeout = "8m"
  }
  serial_device {}
  scsi_hardware = "virtio-scsi-single"
  disk {
    interface    = "scsi0"
    datastore_id = "local"
    import_from  = proxmox_download_file.debian.id
    size         = 80
    discard      = "on"
    iothread     = true
  }
  network_device {
    bridge = "vmbr0"
    model  = "virtio"
  }
  initialization {
    datastore_id      = "local"
    user_data_file_id = proxmox_virtual_environment_file.init.id
    ip_config {
      ipv4 { address = "dhcp" }
    }
  }
  operating_system { type = "l26" }
  lifecycle { prevent_destroy = true }
}
output "addresses" { value = proxmox_virtual_environment_vm.builder.ipv4_addresses }
