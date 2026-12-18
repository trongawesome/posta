// Posta's icons: Hugeicons Stroke Rounded (MIT), drawn with a 2px stroke.
// Every screen imports icons from here, so the stroke and default size are set
// in one place. Pass size, strokeWidth or className to override per use.
import { forwardRef } from "react";
import { HugeiconsIcon, type HugeiconsProps, type IconSvgElement } from "@hugeicons/react";
import {
  Add01Icon as Add01Svg,
  Alert02Icon as Alert02Svg,
  AlertCircleIcon as AlertCircleSvg,
  ArrowDown01Icon as ArrowDown01Svg,
  ArrowDown02Icon as ArrowDown02Svg,
  ArrowDownRight01Icon as ArrowDownRight01Svg,
  ArrowLeft01Icon as ArrowLeft01Svg,
  ArrowRight01Icon as ArrowRight01Svg,
  ArrowUp02Icon as ArrowUp02Svg,
  ArrowUpRight01Icon as ArrowUpRight01Svg,
  AtIcon as AtSvg,
  Attachment01Icon as Attachment01Svg,
  Bookmark02Icon as Bookmark02Svg,
  BubbleChatIcon as BubbleChatSvg,
  Calendar03Icon as Calendar03Svg,
  CalendarClockIcon as CalendarClockSvg,
  Cancel01Icon as Cancel01Svg,
  ChartColumnIcon as ChartColumnSvg,
  ChartLineData01Icon as ChartLineData01Svg,
  Clock01Icon as Clock01Svg,
  Comment01Icon as Comment01Svg,
  ComputerTerminal01Icon as ComputerTerminal01Svg,
  Copy01Icon as Copy01Svg,
  CpuIcon as CpuSvg,
  Cursor01Icon as Cursor01Svg,
  Delete02Icon as Delete02Svg,
  FavouriteIcon as FavouriteSvg,
  GitMergeIcon as GitMergeSvg,
  Globe02Icon as Globe02Svg,
  Heading02Icon as Heading02Svg,
  Image01Icon as Image01Svg,
  ImageAdd01Icon as ImageAdd01Svg,
  ImageNotFound01Icon as ImageNotFound01Svg,
  InformationCircleIcon as InformationCircleSvg,
  Key01Icon as Key01Svg,
  LaptopIcon as LaptopSvg,
  Layers01Icon as Layers01Svg,
  LeftToRightListBulletIcon as LeftToRightListBulletSvg,
  LeftToRightListNumberIcon as LeftToRightListNumberSvg,
  Link01Icon as Link01Svg,
  LinkSquare02Icon as LinkSquare02Svg,
  Loading03Icon as Loading03Svg,
  MagicWand01Icon as MagicWand01Svg,
  MoreHorizontalIcon as MoreHorizontalSvg,
  MusicNote01Icon as MusicNote01Svg,
  Notification02Icon as Notification02Svg,
  PencilEdit01Icon as PencilEdit01Svg,
  PencilEdit02Icon as PencilEdit02Svg,
  PlayIcon as PlaySvg,
  RefreshIcon as RefreshSvg,
  RepeatIcon as RepeatSvg,
  RssIcon as RssSvg,
  Search01Icon as Search01Svg,
  SentIcon as SentSvg,
  Settings02Icon as Settings02Svg,
  Share01Icon as Share01Svg,
  Share08Icon as Share08Svg,
  Shield01Icon as Shield01Svg,
  SlidersHorizontalIcon as SlidersHorizontalSvg,
  SmileIcon as SmileSvg,
  SparklesIcon as SparklesSvg,
  SquareIcon as SquareSvg,
  SquareLock02Icon as SquareLock02Svg,
  Tag01Icon as Tag01Svg,
  TextBoldIcon as TextBoldSvg,
  TextUnderlineIcon as TextUnderlineSvg,
  ThumbsUpIcon as ThumbsUpSvg,
  Tick02Icon as Tick02Svg,
  Upload04Icon as Upload04Svg,
  UserGroupIcon as UserGroupSvg,
  Video01Icon as Video01Svg,
  ViewIcon as ViewSvg,
  ViewOffSlashIcon as ViewOffSlashSvg,
  WebhookIcon as WebhookSvg,
} from "@hugeicons/core-free-icons";

export type IconProps = Omit<HugeiconsProps, "icon" | "altIcon" | "ref">;
export type Icon = ReturnType<typeof make>;

function make(icon: IconSvgElement, name: string) {
  const C = forwardRef<SVGSVGElement, IconProps>((props, ref) => (
    <HugeiconsIcon ref={ref} icon={icon} size={20} strokeWidth={2} {...props} />
  ));
  C.displayName = name;
  return C;
}

export const Add01Icon = make(Add01Svg, "Add01Icon");
export const Alert02Icon = make(Alert02Svg, "Alert02Icon");
export const AlertCircleIcon = make(AlertCircleSvg, "AlertCircleIcon");
export const ArrowDown01Icon = make(ArrowDown01Svg, "ArrowDown01Icon");
export const ArrowDown02Icon = make(ArrowDown02Svg, "ArrowDown02Icon");
export const ArrowDownRight01Icon = make(ArrowDownRight01Svg, "ArrowDownRight01Icon");
export const ArrowLeft01Icon = make(ArrowLeft01Svg, "ArrowLeft01Icon");
export const ArrowRight01Icon = make(ArrowRight01Svg, "ArrowRight01Icon");
export const ArrowUp02Icon = make(ArrowUp02Svg, "ArrowUp02Icon");
export const ArrowUpRight01Icon = make(ArrowUpRight01Svg, "ArrowUpRight01Icon");
export const AtIcon = make(AtSvg, "AtIcon");
export const Attachment01Icon = make(Attachment01Svg, "Attachment01Icon");
export const Bookmark02Icon = make(Bookmark02Svg, "Bookmark02Icon");
export const BubbleChatIcon = make(BubbleChatSvg, "BubbleChatIcon");
export const Calendar03Icon = make(Calendar03Svg, "Calendar03Icon");
export const CalendarClockIcon = make(CalendarClockSvg, "CalendarClockIcon");
export const Cancel01Icon = make(Cancel01Svg, "Cancel01Icon");
export const ChartColumnIcon = make(ChartColumnSvg, "ChartColumnIcon");
export const ChartLineData01Icon = make(ChartLineData01Svg, "ChartLineData01Icon");
export const Clock01Icon = make(Clock01Svg, "Clock01Icon");
export const Comment01Icon = make(Comment01Svg, "Comment01Icon");
export const ComputerTerminal01Icon = make(ComputerTerminal01Svg, "ComputerTerminal01Icon");
export const Copy01Icon = make(Copy01Svg, "Copy01Icon");
export const CpuIcon = make(CpuSvg, "CpuIcon");
export const Cursor01Icon = make(Cursor01Svg, "Cursor01Icon");
export const Delete02Icon = make(Delete02Svg, "Delete02Icon");
export const FavouriteIcon = make(FavouriteSvg, "FavouriteIcon");
export const GitMergeIcon = make(GitMergeSvg, "GitMergeIcon");
export const Globe02Icon = make(Globe02Svg, "Globe02Icon");
export const Heading02Icon = make(Heading02Svg, "Heading02Icon");
export const Image01Icon = make(Image01Svg, "Image01Icon");
export const ImageAdd01Icon = make(ImageAdd01Svg, "ImageAdd01Icon");
export const ImageNotFound01Icon = make(ImageNotFound01Svg, "ImageNotFound01Icon");
export const InformationCircleIcon = make(InformationCircleSvg, "InformationCircleIcon");
export const Key01Icon = make(Key01Svg, "Key01Icon");
export const LaptopIcon = make(LaptopSvg, "LaptopIcon");
export const Layers01Icon = make(Layers01Svg, "Layers01Icon");
export const LeftToRightListBulletIcon = make(LeftToRightListBulletSvg, "LeftToRightListBulletIcon");
export const LeftToRightListNumberIcon = make(LeftToRightListNumberSvg, "LeftToRightListNumberIcon");
export const Link01Icon = make(Link01Svg, "Link01Icon");
export const LinkSquare02Icon = make(LinkSquare02Svg, "LinkSquare02Icon");
export const Loading03Icon = make(Loading03Svg, "Loading03Icon");
export const MagicWand01Icon = make(MagicWand01Svg, "MagicWand01Icon");
export const MoreHorizontalIcon = make(MoreHorizontalSvg, "MoreHorizontalIcon");
export const MusicNote01Icon = make(MusicNote01Svg, "MusicNote01Icon");
export const Notification02Icon = make(Notification02Svg, "Notification02Icon");
export const PencilEdit01Icon = make(PencilEdit01Svg, "PencilEdit01Icon");
export const PencilEdit02Icon = make(PencilEdit02Svg, "PencilEdit02Icon");
export const PlayIcon = make(PlaySvg, "PlayIcon");
export const RefreshIcon = make(RefreshSvg, "RefreshIcon");
export const RepeatIcon = make(RepeatSvg, "RepeatIcon");
export const RssIcon = make(RssSvg, "RssIcon");
export const Search01Icon = make(Search01Svg, "Search01Icon");
export const SentIcon = make(SentSvg, "SentIcon");
export const Settings02Icon = make(Settings02Svg, "Settings02Icon");
export const Share01Icon = make(Share01Svg, "Share01Icon");
export const Share08Icon = make(Share08Svg, "Share08Icon");
export const Shield01Icon = make(Shield01Svg, "Shield01Icon");
export const SlidersHorizontalIcon = make(SlidersHorizontalSvg, "SlidersHorizontalIcon");
export const SmileIcon = make(SmileSvg, "SmileIcon");
export const SparklesIcon = make(SparklesSvg, "SparklesIcon");
export const SquareIcon = make(SquareSvg, "SquareIcon");
export const SquareLock02Icon = make(SquareLock02Svg, "SquareLock02Icon");
export const Tag01Icon = make(Tag01Svg, "Tag01Icon");
export const TextBoldIcon = make(TextBoldSvg, "TextBoldIcon");
export const TextUnderlineIcon = make(TextUnderlineSvg, "TextUnderlineIcon");
export const ThumbsUpIcon = make(ThumbsUpSvg, "ThumbsUpIcon");
export const Tick02Icon = make(Tick02Svg, "Tick02Icon");
export const Upload04Icon = make(Upload04Svg, "Upload04Icon");
export const UserGroupIcon = make(UserGroupSvg, "UserGroupIcon");
export const Video01Icon = make(Video01Svg, "Video01Icon");
export const ViewIcon = make(ViewSvg, "ViewIcon");
export const ViewOffSlashIcon = make(ViewOffSlashSvg, "ViewOffSlashIcon");
export const WebhookIcon = make(WebhookSvg, "WebhookIcon");
