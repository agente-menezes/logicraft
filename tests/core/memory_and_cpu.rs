use super::support::{bit, circuit_with_sources, empty_with};
use logic_workbench::circuit::{Circuit, Kind, Node, Point, Signal, Wire};
use logic_workbench::examples::Example;
use logic_workbench::format::CircuitDocument as _;
use logic_workbench::sim::Simulator;
use logic_workbench::{circuit, import, rom, sim, subcircuit};

#[test]
fn rom_preserves_large_compressed_images_and_tristates_when_deselected() {
    let image = rom::RomImage::from_text("16777215*0, 0xFFFF").unwrap();
    assert_eq!(image.len(), 1 << 24);
    assert_eq!(image.to_text(), "16777215*0,ffff");
    assert_eq!(image.word((1 << 24) - 2), 0);
    assert_eq!(image.word((1 << 24) - 1), 0xffff);
    assert!(rom::RomImage::from_text("16777216*0,1").is_err());

    let mut node = Node::new(Kind::Rom, Point(0, 0), "");
    node.address_bits = 24;
    node.bits = 8;
    node.rom = Some(std::sync::Arc::new(image));
    let circuit = circuit_with_sources(node);
    let restored = Circuit::from_json(&circuit.to_json()).unwrap();
    assert_eq!(restored.nodes, circuit.nodes);
    assert_eq!(restored.wires, circuit.wires);
    let mut sim = Simulator::new(&restored);
    sim.set_source(0, Signal::Bits((1 << 24) - 1, 24));
    sim.settle();
    assert_eq!(sim.at(Point(60, 20)), Signal::Z);
    sim.set_source(1, bit(1));
    sim.settle();
    assert_eq!(sim.at(Point(60, 20)), Signal::Bits(0xff, 8));
}

#[test]
fn bank_snapshots_keep_older_values_and_rewiring_preserves_live_words() {
    let circuit = Example::LiveRegisterBank.circuit();
    let index = |name| {
        circuit
            .nodes
            .iter()
            .position(|node| node.label == name)
            .unwrap()
    };
    let mut sim = Simulator::new(&circuit);
    let before = sim.signal_view();
    sim.set_source(index("CLK"), bit(1));
    sim.settle();
    assert_eq!(
        before.register_words(0, 0).unwrap().get(1),
        Signal::Bits(0, 8)
    );
    assert_eq!(
        sim.register_words(0, 0).unwrap().get(1),
        Signal::Bits(0x25, 8)
    );
    let mut changed = circuit.clone();
    changed.nodes[0].label = "Renamed".to_owned();
    let edited = sim.after_edit(&circuit, &changed);
    assert_eq!(
        edited.register_words(0, 0).unwrap().get(1),
        Signal::Bits(0x25, 8)
    );
}

#[test]
fn mos6502_executes_a_rom_program_on_the_circuit_bus_under_every_kernel() {
    use sim::Kernel;

    let cpu = Node::new(Kind::Mos6502, Point(0, 0), "");
    let pins = cpu.pins();
    let cpu_pin = |index: usize| cpu.transform(pins[index].offset);
    let mut rom = Node::new(Kind::Rom, Point(240, 0), "");
    rom.bits = 8;
    rom.address_bits = 16;
    let firmware = [0xa9, 0x42, 0x8d, 0x00, 0x20, 0x4c, 0x05, 0x80];
    let image = rom::RomImage::default()
        .patched(0x8000, &rom::RomImage::from_bytes(&firmware).unwrap())
        .unwrap()
        .patched(0xfffc, &rom::RomImage::from_bytes(&[0, 0x80]).unwrap())
        .unwrap();
    let mut exported = Vec::new();
    rom::export_words(&mut exported, 8, 0x8000..0x8008, |address| {
        Some(image.word(address as u32))
    })
    .unwrap();
    assert_eq!(exported, firmware);
    rom.rom = Some(std::sync::Arc::new(image));
    let rom_pins = rom.pins();
    let rom_pin = |index: usize| rom.transform(rom_pins[index].offset);
    let [address, rw, sync, data] = [cpu_pin(7), cpu_pin(8), cpu_pin(9), cpu_pin(6)];
    let bus = Point(320, 140);
    let data_out_junction = Point(cpu_pin(10).0, bus.1);
    let mut nodes = vec![cpu.clone(), rom.clone()];
    for (index, name) in ["Clock", "Reset", "Ready"].into_iter().enumerate() {
        let mut input = Node::new(Kind::Input, cpu_pin(index), name);
        input.initial = u64::from(index != 0);
        nodes.push(input);
    }
    let circuit = empty_with(
        nodes,
        vec![
            Wire(address, rom_pin(0)),
            Wire(rw, rom_pin(1)),
            Wire(rom_pin(2), Point(bus.0, rom_pin(2).1)),
            Wire(Point(bus.0, rom_pin(2).1), bus),
            Wire(bus, data_out_junction),
            Wire(data_out_junction, Point(data.0, bus.1)),
            Wire(data, Point(data.0, bus.1)),
            Wire(cpu_pin(10), data_out_junction),
        ],
    );
    let restored = Circuit::from_json(&circuit.to_json()).unwrap();
    assert_eq!(restored.nodes, circuit.nodes);
    assert_eq!(restored.wires, circuit.wires);

    let drive = |sim: &mut Simulator, pin, value| {
        sim.set_source(pin, bit(value));
        sim.settle();
    };
    let cycle = |sim: &mut Simulator| {
        let previous = [sim.at(address), sim.at(rw), sim.at(sync), sim.at(data)];
        drive(sim, 2, 1);
        assert_eq!(
            [sim.at(address), sim.at(rw), sim.at(sync), sim.at(data)],
            previous
        );
        drive(sim, 2, 0);
    };
    for kernel in [Kernel::FullScan, Kernel::Dirty, Kernel::Planned] {
        let mut sim = Simulator::with_kernel(&restored, kernel);
        sim.settle();
        for _ in 0..5 {
            cycle(&mut sim);
        }
        assert_eq!(sim.at(address), Signal::Bits(0xfffc, 16));
        assert_eq!(sim.at(rw), bit(1));
        drive(&mut sim, 4, 0);
        cycle(&mut sim);
        assert_eq!(sim.at(address), Signal::Bits(0xfffc, 16));
        drive(&mut sim, 4, 1);
        cycle(&mut sim);
        assert_eq!(sim.at(address), Signal::Bits(0xfffd, 16));
        assert_eq!(sim.at(data), Signal::Bits(0x80, 8));
        cycle(&mut sim);
        assert_eq!(sim.at(address), Signal::Bits(0x8000, 16));
        assert_eq!(sim.at(sync), bit(1));
        assert_eq!(sim.at(data), Signal::Bits(0xa9, 8));

        drive(&mut sim, 2, 1);
        let mut edited = restored.clone();
        edited.nodes[0].label = "Processor".into();
        let mut sim = sim.after_edit(&restored, &edited);
        assert_eq!(sim.at(address), Signal::Bits(0x8000, 16));
        drive(&mut sim, 2, 0);
        assert_eq!(sim.at(address), Signal::Bits(0x8001, 16));
        for _ in 0..4 {
            cycle(&mut sim);
        }
        assert_eq!(sim.at(address), Signal::Bits(0x2000, 16));
        assert_eq!(sim.at(rw), bit(0));
        assert_eq!(sim.at(sync), bit(0));
        assert_eq!(sim.at(data), Signal::Bits(0x42, 8));
        drive(&mut sim, 4, 0);
        cycle(&mut sim);
        assert_eq!(sim.at(address), Signal::Bits(0x8005, 16));
        assert_eq!(sim.at(rw), bit(1));
        assert_eq!(sim.at(data), Signal::Bits(0x4c, 8));

        drive(&mut sim, 4, 1);
        drive(&mut sim, 3, 0);
        let held = sim.at(address);
        for _ in 0..8 {
            cycle(&mut sim);
            assert_eq!(sim.at(address), held);
            assert_eq!(sim.at(rw), bit(1));
            assert_eq!(sim.at(sync), bit(0));
        }
        drive(&mut sim, 3, 1);
        for _ in 0..7 {
            cycle(&mut sim);
        }
        assert_eq!(sim.at(address), Signal::Bits(0x8000, 16));
        assert_eq!(sim.at(sync), bit(1));
    }
}

#[test]
fn mos6502_trace_records_accepted_bus_reads_and_skips_rdy_stalls() {
    use rom::RomImage;
    use sim::Kernel;
    let mut circuit = Example::Mos6502System.circuit();
    let find = |circuit: &Circuit, kind| {
        circuit
            .nodes
            .iter()
            .position(|node| node.kind == kind)
            .unwrap()
    };
    let cpu = find(&circuit, Kind::Mos6502);
    let clock = find(&circuit, Kind::Clock);
    let reset = find(&circuit, Kind::ResetButton);
    let rom = find(&circuit, Kind::Rom);
    let image = circuit.nodes[rom]
        .rom
        .as_ref()
        .unwrap()
        .patched(0x10, &RomImage::from_bytes(&[0x40]).unwrap())
        .unwrap()
        .patched(0x7ffa, &RomImage::from_bytes(&[0x10, 0x80]).unwrap())
        .unwrap();
    circuit.nodes[rom].rom = Some(std::sync::Arc::new(image));
    let pins = circuit.nodes[cpu].pins();
    let ready = circuit.nodes.len();
    for pin in [2, 4] {
        let mut source = Node::new(
            Kind::Input,
            circuit.nodes[cpu].transform(pins[pin].offset),
            pins[pin].name,
        );
        source.initial = 1;
        circuit.nodes.push(source);
    }
    let drive = |sim: &mut Simulator, index, state| {
        sim.set_source(index, bit(state));
        sim.settle();
    };
    let cycles = |sim: &mut Simulator, count| {
        for _ in 0..count {
            drive(sim, clock, 1);
            drive(sim, clock, 0);
        }
    };
    for kernel in [Kernel::FullScan, Kernel::Dirty, Kernel::Planned] {
        let mut sim = Simulator::with_kernel(&circuit, kernel);
        sim.trace_cpu(Some((Vec::new(), cpu)));
        cycles(&mut sim, 7);
        drive(&mut sim, ready, 0);
        cycles(&mut sim, 4);
        assert!(sim.instructions().unwrap().is_empty());
        drive(&mut sim, ready, 1);
        cycles(&mut sim, 22);
        let trace = sim.instructions().unwrap();
        assert_eq!(
            trace
                .iter()
                .take(4)
                .map(|row| row.disassemble())
                .collect::<Vec<_>>(),
            ["LDX #$FF", "TXS", "JSR $8009", "INC $0200"]
        );
        sim.set_kernel(if kernel == Kernel::Planned {
            Kernel::Dirty
        } else {
            Kernel::Planned
        });
        drive(&mut sim, ready + 1, 0);
        cycles(&mut sim, 20);
        drive(&mut sim, ready + 1, 1);
        assert!(
            sim.instructions()
                .unwrap()
                .iter()
                .any(|row| row.address == 0x8010 && row.disassemble() == "RTI")
        );
        let before = sim.instructions().unwrap().len();
        sim.press_button(reset, true);
        sim.settle();
        cycles(&mut sim, 10);
        assert_eq!(sim.instructions().unwrap().len(), before);
        sim.press_button(reset, false);
        sim.settle();
        cycles(&mut sim, 8);
        assert_eq!(sim.instructions().unwrap().back().unwrap().address, 0x8000);
        sim.trace_cpu(None);
        assert!(sim.instructions().is_none());
    }
}

#[test]
fn asynchronous_sram_releases_the_bus_and_commits_qualified_writes() {
    let mut chip = Node::new(Kind::Sram, Point(0, 0), "");
    chip.bits = 8;
    let output = chip.pins()[5].offset;
    let mut circuit = circuit_with_sources(chip);
    circuit.wire_path(&[Point(0, 20), output]);
    for kernel in [
        sim::Kernel::FullScan,
        sim::Kernel::Dirty,
        sim::Kernel::Planned,
    ] {
        let mut sim = Simulator::with_kernel(&circuit, kernel);
        let drive = |sim: &mut Simulator, pin, value| {
            sim.set_source(pin, value);
            sim.settle();
        };
        let words = |sim: &Simulator| sim.register_words(0, 5).unwrap().get(0);
        drive(&mut sim, 1, Signal::Bits(0xa5, 8));
        assert_eq!(sim.at(output), Signal::Bits(0xa5, 8));
        assert_eq!(words(&sim), Signal::Bits(0, 8));
        drive(&mut sim, 4, bit(1));
        drive(&mut sim, 1, Signal::Z);
        assert_eq!(sim.at(output), Signal::Bits(0xa5, 8));
        drive(&mut sim, 1, Signal::Bits(0x5a, 8));
        assert_eq!(sim.at(output), Signal::Conflict);
        drive(&mut sim, 3, bit(1));
        assert_eq!(sim.at(output), Signal::Bits(0x5a, 8));
        drive(&mut sim, 4, bit(0));
        drive(&mut sim, 2, bit(1));
        assert_eq!(words(&sim), Signal::Bits(0x5a, 8));
        drive(&mut sim, 1, Signal::Z);
        assert_eq!(sim.at(output), Signal::Z);
    }
}

#[test]
fn memory_images_patch_ranges_and_update_live_banks_across_kernels() {
    use rom::RomImage;
    let bytes = RomImage::from_bytes(&[0x12, 0x34, 0x56]).unwrap();
    let patched = RomImage::from_text("16777216*0")
        .unwrap()
        .patched(0x123400, &bytes)
        .unwrap();
    assert_eq!(patched.to_text(), "1192960*0,12,34,56,15584253*0");
    assert!(!bytes.fits(2, 4, 0xff));
    assert!(!RomImage::from_text("12,100").unwrap().fits(0, 4, 0xff));

    let mut circuit = Example::LiveRegisterBank.circuit();
    circuit.nodes[0].ram_image = Some(std::sync::Arc::new(RomImage::from_text("0,21").unwrap()));
    let restored = Circuit::from_json(&circuit.to_json()).unwrap();
    assert_eq!(restored.nodes, circuit.nodes);
    for kernel in [
        sim::Kernel::FullScan,
        sim::Kernel::Dirty,
        sim::Kernel::Planned,
    ] {
        let mut sim = Simulator::with_kernel(&restored, kernel);
        let output = circuit.nodes[0].transform(circuit.nodes[0].pins()[6].offset);
        assert_eq!(sim.at(output), Signal::Bits(0x21, 8));
        let snapshot = sim.signal_view();
        sim.patch_ram(0, 0, 1, &bytes);
        sim.settle();
        assert_eq!(sim.at(output), Signal::Bits(0x12, 8));
        assert_eq!(
            snapshot.register_words(0, 0).unwrap().get(1),
            Signal::Bits(0x21, 8)
        );
        sim.patch_ram(0, 0, 3, &bytes);
        assert_eq!(
            sim.register_words(0, 0).unwrap().get(3),
            Signal::Bits(0x56, 8)
        );
    }
}

#[test]
fn ram_and_cpu_commands_respect_subcircuit_scope_boundaries() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Storage.logicraft");
    let mut ram = Node::new(Kind::Sram, Point(0, 0), "RAM");
    ram.address_bits = 4;
    ram.bits = 8;
    let mut child = Circuit::default();
    child.nodes.extend([
        ram,
        Node::new(Kind::Mos6502, Point(200, 0), "CPU"),
        Node::new(Kind::Input, Point(0, 200), "Input"),
    ]);
    child.save(&path).unwrap();
    let module = import::module(&path).unwrap();
    let mut parent = Circuit::default();
    parent.nodes.extend([
        subcircuit::component(module.clone(), Point(0, 0)),
        subcircuit::component(module, Point(300, 0)),
    ]);
    let mut sim = Simulator::new(&parent);
    let first = sim.scope(&[0]).unwrap();
    let second = sim.scope(&[1]).unwrap();
    let bytes = rom::RomImage::from_bytes(&[0x6d]).unwrap();
    sim.patch_ram(first, 0, 1, &bytes);
    sim.patch_ram(first, child.nodes.len(), 1, &bytes);
    sim.patch_ram(second, usize::MAX, 1, &bytes);
    assert_eq!(
        sim.register_words(first, 0).unwrap().get(1),
        Signal::Bits(0x6d, 8)
    );
    assert_eq!(
        sim.register_words(second, 0).unwrap().get(1),
        Signal::Bits(0, 8)
    );

    sim.trace_cpu(Some((vec![1], 1)));
    assert!(sim.instructions().is_some());
    sim.trace_cpu(Some((vec![0], child.nodes.len() + 1)));
    assert!(sim.instructions().is_none());
}

#[test]
fn spi_sd_card_persists_sectors_and_runs_under_every_kernel() {
    use circuit::{GRID, PinLayout};
    use sim::Kernel;
    use std::io::{Read, Seek, SeekFrom};

    struct Master {
        sim: Simulator,
        miso: Point,
    }

    impl Master {
        fn drive(&mut self, pin: usize, level: bool) {
            self.sim.set_source(pin, bit(u64::from(level)));
            self.sim.settle();
        }

        fn byte(&mut self, byte: u8) -> u8 {
            let mut incoming = 0;
            for shift in (0..8).rev() {
                self.drive(2, byte & (1 << shift) != 0);
                self.drive(1, true);
                let read = self.sim.at(self.miso);
                assert!(matches!(read, Signal::Bits(0 | 1, 1)));
                incoming = (incoming << 1) | u8::from(read == bit(1));
                self.drive(1, false);
            }
            incoming
        }

        fn wait_for_byte(&mut self) -> u8 {
            for _ in 0..16 {
                let value = self.byte(0xff);
                if value != 0xff {
                    return value;
                }
            }
            panic!("SD card did not respond");
        }

        fn command(&mut self, number: u8, argument: u32, crc: u8) -> u8 {
            self.byte(0x40 | number);
            for byte in argument.to_be_bytes() {
                self.byte(byte);
            }
            self.byte(crc);
            self.wait_for_byte()
        }

        fn read_sector(&mut self) -> Vec<u8> {
            assert_eq!(self.wait_for_byte(), 0xfe);
            let data = (0..512).map(|_| self.byte(0xff)).collect();
            self.byte(0xff);
            self.byte(0xff);
            data
        }

        fn write_sector(&mut self, token: u8, pattern: &[u8]) {
            self.byte(token);
            for &byte in pattern {
                self.byte(byte);
            }
            self.byte(0xff);
            self.byte(0xff);
            assert_eq!(self.wait_for_byte(), 0x05);
            assert_eq!(self.byte(0xff), 0);
            assert_eq!(self.byte(0xff), 0xff);
        }
    }

    for kernel in [Kernel::FullScan, Kernel::Dirty, Kernel::Planned] {
        let temp = tempfile::tempdir().unwrap();
        let image = temp.path().join("card & image.img");
        let mut card = Node::new(Kind::SdCard, Point(200, 0), "Storage");
        card.sd_card.image = image.to_str().unwrap().into();
        card.sd_card.size_mib = 1;
        let pins = card.pins();
        let miso = Point(460, GRID);
        let mut circuit = Circuit::default();
        circuit.nodes.push(card.clone());
        for (index, pin) in pins[..3].iter().enumerate() {
            let mut node = Node::new(Kind::Input, Point(0, pin.offset.1), pin.name);
            node.initial = u64::from(index == 2);
            circuit.wire_path(&[node.pos, card.transform(pin.offset)]);
            circuit.nodes.push(node);
        }
        circuit.wire_path(&[card.transform(pins[3].offset), miso]);
        let options = Circuit::from_json(&circuit.to_json()).unwrap();
        assert_eq!(options.nodes, circuit.nodes);

        let mut master = Master {
            sim: Simulator::with_kernel(&circuit, kernel),
            miso,
        };
        master.drive(3, false);
        assert_eq!(master.sim.at(miso), Signal::Z);
        assert!(!image.exists());
        logic_workbench::sdcard::mount(&mut master.sim, card.sd_card.image.clone());
        master.sim.settle();
        assert_eq!(master.sim.at(miso), bit(1));
        assert_eq!(master.command(0, 0, 0x01), 0x09);
        assert!(!image.exists());
        assert_eq!(master.command(0, 0, 0x95), 1);
        assert_eq!(image.metadata().unwrap().len(), 1_048_576);
        master.drive(3, true);
        assert_eq!(master.sim.at(miso), Signal::Z);
        master.drive(3, false);
        assert_eq!(master.command(8, 0x1aa, 0x87), 1);
        assert_eq!(
            (0..4).map(|_| master.byte(0xff)).collect::<Vec<_>>(),
            [0, 0, 1, 0xaa]
        );
        assert_eq!(master.command(55, 0, 1), 1);
        master.drive(3, true);
        master.drive(3, false);
        assert_eq!(master.command(41, 1 << 30, 1), 0);
        for layout in PinLayout::ALL {
            master.drive(3, true);
            let mut changed = circuit.clone();
            card.pin_layout = layout;
            changed.set_node(0, card.clone());
            let saved = Circuit::from_json(&changed.to_json()).unwrap();
            assert_eq!(saved.nodes, changed.nodes);
            assert_eq!(saved.wires, changed.wires);
            master.sim = master.sim.after_edit(&circuit, &saved);
            circuit = saved;
            assert_eq!(master.sim.at(miso), Signal::Z);
            master.drive(3, false);
            assert_eq!(master.command(58, 0, 1), 0, "{kernel:?} {layout:?}");
            assert_eq!(
                (0..4).map(|_| master.byte(0xff)).collect::<Vec<_>>(),
                [0xc0, 0xff, 0x80, 0]
            );
        }
        assert_eq!(master.command(17, 2048, 1), 0x20);

        assert_eq!(master.command(17, 1, 1), 0);
        assert_eq!(master.read_sector(), vec![0; 512]);
        let pattern: Vec<_> = (0..512).map(|i| (i * 43) as u8).collect();
        let other = vec![0x69; 512];
        let last = vec![0x17; 512];

        assert_eq!(master.command(24, 1, 1), 0);
        master.byte(0xfe);
        for &byte in &pattern[..100] {
            master.byte(byte);
        }
        master.drive(3, true);
        master.drive(3, false);
        assert_eq!(master.command(17, 1, 1), 0);
        assert_eq!(master.read_sector(), vec![0; 512]);

        assert_eq!(master.command(24, 1, 1), 0);
        master.write_sector(0xfe, &pattern);
        assert_eq!(master.command(25, 2, 1), 0);
        master.write_sector(0xfc, &other);
        master.write_sector(0xfc, &last);
        master.byte(0xfd);
        assert_eq!(master.byte(0xff), 0);
        assert_eq!(master.byte(0xff), 0xff);

        let mut edited = circuit.clone();
        edited
            .nodes
            .push(Node::new(Kind::Note, Point(0, 500), "Unrelated edit"));
        master.sim = master.sim.after_edit(&circuit, &edited);
        assert_eq!(master.command(18, 1, 1), 0);
        assert_eq!(master.read_sector(), pattern);
        assert_eq!(master.read_sector(), other);
        assert_eq!(master.read_sector(), last);
        assert_eq!(master.command(12, 0, 1), 0);
        assert_eq!(master.byte(0xff), 0);
        assert_eq!(master.byte(0xff), 0xff);
        assert!(master.sim.sd_card_error(0, 0).is_none());
        drop(master);

        let mut file = std::fs::File::open(image).unwrap();
        file.seek(SeekFrom::Start(512)).unwrap();
        let mut disk = vec![0; 1536];
        file.read_exact(&mut disk).unwrap();
        assert_eq!(&disk[..512], pattern);
        assert_eq!(&disk[512..1024], other);
        assert_eq!(&disk[1024..], last);
    }
}
