/* SPDX-License-Identifier: GPL-2.0-only
 * This folder is under the GNU General Public License, version 2 (see COPYING), because it works
 * inside the Linux kernel. The rest of Spindle is a separate program under its own licence.
 *
 * Loading this switches the USB-C port of a Paperwhite 11 (5.19.2) to host mode; unloading it
 * switches back. Both functions are the kernel's own (drivers/extcon/extcon-usb-gpio.c). */
void mt_usb_host_connect(void);
void mt_usb_host_disconnect(void);

int init_module(void) { mt_usb_host_connect(); return 0; }
void cleanup_module(void) { mt_usb_host_disconnect(); }

/* struct module of 4.9.77-lab126: 0x200 bytes, name at 0x0c, init at 0xdc, exit at 0x1cc. */
struct module_record {
	char before[0x0c]; char name[0x38]; char a[0xdc - 0x44];
	int (*init)(void); char b[0x1cc - 0xe0];
	void (*exit)(void); char c[0x200 - 0x1d0];
};
_Static_assert(sizeof(struct module_record) == 0x200, "size");
__attribute__((section(".gnu.linkonce.this_module"), used, aligned(64)))
struct module_record __this_module = { .name = "spindle_port", .init = init_module, .exit = cleanup_module };

struct version { unsigned int crc; char name[60]; };
__attribute__((section("__versions"), used))
static const struct version versions[] = {
	{ 0xbd9734db, "module_layout" },
	{ 0xb530274e, "mt_usb_host_connect" },
	{ 0x62ffcd4b, "mt_usb_host_disconnect" },
};
#define INFO(n, s) __attribute__((section(".modinfo"), used, aligned(1))) static const char info_##n[] = s
INFO(licence, "license=GPL");
INFO(depends, "depends=");
INFO(vermagic, "vermagic=4.9.77-lab126 SMP preempt mod_unload modversions ARMv7 p2v8 ");
